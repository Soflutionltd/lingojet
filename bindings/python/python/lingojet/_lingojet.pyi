__version__: str

class LingojetError(Exception):
    """A model that could not be downloaded or loaded, a pair no model covers."""

class Translator:
    """Translates one language pair, on this machine."""

    @staticmethod
    def download(
        source: str, target: str, cache_dir: str | None = None, threads: int = 0
    ) -> Translator:
        """The translator for source -> target ("en", "fr"...), its models
        downloaded into cache_dir (default: the user cache folder) the first
        time. A pair without English goes through English. threads: CPU cores,
        0 for all."""

    @staticmethod
    def from_files(
        source: str,
        target: str,
        model: str,
        source_vocabulary: str,
        target_vocabulary: str,
        threads: int = 0,
    ) -> Translator:
        """The translator for model files at hand."""

    @property
    def source_language(self) -> str: ...
    @property
    def target_language(self) -> str: ...
    @property
    def pivot(self) -> str | None:
        """The language a pair without English goes through, if it does."""

    def translate(self, text: str) -> str:
        """text translated, any length, sentence by sentence."""

    def translate_texts(self, texts: list[str]) -> list[str]:
        """Several texts translated together, in the same order."""

    def translate_html(self, html: str) -> str:
        """HTML translated, tags kept: a page stays a page, a fragment a fragment."""

def cached_models(cache_dir: str | None = None) -> list[tuple[str, int]]:
    """The downloaded models, as (name, bytes): ("en-fr", 36700000)."""

def remove_model(name: str, cache_dir: str | None = None) -> bool:
    """Delete a downloaded model ("en-fr"): True if it was there."""

def kernel() -> str:
    """The CPU kernel translations run on ("i8mm+neon64", "avx2"...)."""
