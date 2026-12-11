//! Thread-safe LRU pool of memory-mapped Lingojet translation engines + model catalog cache.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lingojet::cache::{ensure_model, Cache, ModelFiles};
use lingojet::engine::{Engine, Translation};
use lingojet::fetch::NetworkFetch;
use lingojet::remote::{fetch_records, Record};
use lingojet::route::{resolve_route, Route};

const CATALOG_TTL: Duration = Duration::from_secs(6 * 3600);

struct CachedCatalog {
    records: Vec<Record>,
    languages: Vec<String>,
    fetched_at: Instant,
}

struct LruPool {
    entries: HashMap<(String, String), Arc<Translation>>,
    order: VecDeque<(String, String)>,
    max_pairs: usize,
}

impl LruPool {
    fn new(max_pairs: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            max_pairs: max_pairs.max(1),
        }
    }

    fn get(&mut self, key: &(String, String)) -> Option<Arc<Translation>> {
        let found = self.entries.get(key).cloned()?;
        self.touch(key);
        Some(found)
    }

    fn insert(&mut self, key: (String, String), value: Arc<Translation>) {
        if self.entries.contains_key(&key) {
            self.entries.insert(key.clone(), value);
            self.touch(&key);
            return;
        }
        while self.entries.len() >= self.max_pairs {
            if let Some(evicted) = self.order.pop_front() {
                self.entries.remove(&evicted);
            } else {
                break;
            }
        }
        self.entries.insert(key.clone(), value);
        self.order.push_back(key);
    }

    fn touch(&mut self, key: &(String, String)) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
    }

    fn keys(&self) -> Vec<String> {
        self.order
            .iter()
            .map(|(src, trg)| format!("{src}->{trg}"))
            .collect()
    }
}

type PairKey = (String, String);
type PairLocks = HashMap<PairKey, Arc<Mutex<()>>>;

pub struct EnginePool {
    cache_dir: PathBuf,
    threads: usize,
    catalog: Mutex<Option<CachedCatalog>>,
    pool: Mutex<LruPool>,
    /// Per-pair loading lock so concurrent cold requests for the same pair download/load once.
    pair_locks: Mutex<PairLocks>,
}

fn load_engine_mmapped(files: &ModelFiles, threads: usize) -> Result<Engine, String> {
    let engine = Engine::load_mmapped(&files.model, &files.src_vocab, &files.trg_vocab)?;
    Ok(engine.with_threads(threads))
}

fn extract_languages(records: &[Record]) -> Vec<String> {
    let mut langs = BTreeSet::new();
    for rec in records {
        if !rec.src.is_empty() {
            langs.insert(rec.src.clone());
        }
        if !rec.trg.is_empty() {
            langs.insert(rec.trg.clone());
        }
    }
    langs.into_iter().collect()
}

impl EnginePool {
    pub fn new(cache_dir: PathBuf, threads: usize, max_pairs: usize) -> Self {
        Self {
            cache_dir,
            threads: threads.max(1),
            catalog: Mutex::new(None),
            pool: Mutex::new(LruPool::new(max_pairs)),
            pair_locks: Mutex::new(HashMap::new()),
        }
    }

    /// Return cached model records, refreshing from `https://lingojet-models.soflution.com/records.json`
    /// (with Mozilla fallback) when absent or older than `CATALOG_TTL`.
    fn records(&self) -> Result<Vec<Record>, String> {
        {
            let guard = self.catalog.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.as_ref() {
                if cached.fetched_at.elapsed() < CATALOG_TTL {
                    return Ok(cached.records.clone());
                }
            }
        }
        let fetch = NetworkFetch::new();
        match fetch_records(&fetch) {
            Ok(records) => {
                let languages = extract_languages(&records);
                let mut guard = self.catalog.lock().unwrap_or_else(|e| e.into_inner());
                *guard = Some(CachedCatalog {
                    records: records.clone(),
                    languages,
                    fetched_at: Instant::now(),
                });
                Ok(records)
            }
            Err(err) => {
                // If we already had a stale catalog in memory, keep using it rather than failing.
                let guard = self.catalog.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(cached) = guard.as_ref() {
                    return Ok(cached.records.clone());
                }
                Err(err)
            }
        }
    }

    /// Languages supported by the catalog (triggers a lazy catalog load if empty).
    pub fn languages(&self) -> Result<Vec<String>, String> {
        {
            let guard = self.catalog.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.as_ref() {
                if cached.fetched_at.elapsed() < CATALOG_TTL {
                    return Ok(cached.languages.clone());
                }
            }
        }
        let _ = self.records()?;
        let guard = self.catalog.lock().unwrap_or_else(|e| e.into_inner());
        Ok(guard
            .as_ref()
            .map(|c| c.languages.clone())
            .unwrap_or_default())
    }

    /// Non-blocking snapshot for `/health`.
    pub fn health_snapshot(&self) -> (Vec<String>, usize) {
        let cached_pairs = self.pool.lock().unwrap_or_else(|e| e.into_inner()).keys();
        let languages_count = self
            .catalog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|c| c.languages.len())
            .unwrap_or(0);
        (cached_pairs, languages_count)
    }

    /// Fetch (or cold-load with SHA-256 verified disk cache + mmap) a `Translation` for `src->trg`.
    pub fn get_or_load(&self, src: &str, trg: &str) -> Result<Arc<Translation>, String> {
        let key = (src.to_string(), trg.to_string());
        if let Some(found) = self
            .pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            return Ok(found);
        }

        // Deduplicate concurrent cold loads for the same language pair.
        let pair_lock = {
            let mut locks = self.pair_locks.lock().unwrap_or_else(|e| e.into_inner());
            locks
                .entry(key.clone())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _load_guard = pair_lock.lock().unwrap_or_else(|e| e.into_inner());

        // Double-check cache after acquiring the pair lock.
        if let Some(found) = self
            .pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            return Ok(found);
        }

        let cache = Cache::with_root(&self.cache_dir).with_progress(false);
        let translation = self.load_from_cache_or_mirror(&cache, src, trg)?;
        let arc = Arc::new(translation);
        self.pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, arc.clone());
        Ok(arc)
    }

    fn load_from_cache_or_mirror(
        &self,
        cache: &Cache,
        src: &str,
        trg: &str,
    ) -> Result<Translation, String> {
        let fetch = NetworkFetch::new();
        match self.records() {
            Ok(records) => match resolve_route(&records, src, trg)? {
                Route::Direct { src, trg } => {
                    let files = ensure_model(&fetch, cache, &records, &src, &trg)?;
                    Ok(Translation::Direct(load_engine_mmapped(
                        &files,
                        self.threads,
                    )?))
                }
                Route::Pivot { src, pivot, trg } => {
                    let leg1 = ensure_model(&fetch, cache, &records, &src, &pivot)?;
                    let leg2 = ensure_model(&fetch, cache, &records, &pivot, &trg)?;
                    Ok(Translation::Pivot {
                        pivot,
                        first: load_engine_mmapped(&leg1, self.threads)?,
                        second: load_engine_mmapped(&leg2, self.threads)?,
                    })
                }
            },
            Err(net_err) => {
                // Offline disk-cache fallback.
                if let Some(files) = cache.cached_model(src, trg) {
                    return Ok(Translation::Direct(load_engine_mmapped(
                        &files,
                        self.threads,
                    )?));
                }
                if src != "en" && trg != "en" {
                    if let (Some(leg1), Some(leg2)) =
                        (cache.cached_model(src, "en"), cache.cached_model("en", trg))
                    {
                        return Ok(Translation::Pivot {
                            pivot: "en".to_string(),
                            first: load_engine_mmapped(&leg1, self.threads)?,
                            second: load_engine_mmapped(&leg2, self.threads)?,
                        });
                    }
                }
                Err(format!(
                    "model {src}->{trg} not cached and catalog unavailable: {net_err}"
                ))
            }
        }
    }
}
