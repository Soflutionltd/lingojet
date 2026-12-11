//! Exact-match UI glossary for short web navigation labels and buttons.
//!
//! Neural translation models (especially through an English pivot like fr->en->de)
//! occasionally mistranslate isolated 1-3 word UI labels ("Accueil" -> "Reception").
//! This small built-in table intercepts exact short UI matches across the 6 main
//! European web languages while preserving source casing, leaving all longer prose
//! to Lingojet's neural engine.

struct Entry {
    fr: &'static str,
    en: &'static str,
    de: &'static str,
    es: &'static str,
    it: &'static str,
    pt: &'static str,
}

const UI_ENTRIES: &[Entry] = &[
    Entry {
        fr: "accueil",
        en: "home",
        de: "startseite",
        es: "inicio",
        it: "home",
        pt: "início",
    },
    Entry {
        fr: "contact",
        en: "contact",
        de: "kontakt",
        es: "contacto",
        it: "contatti",
        pt: "contacto",
    },
    Entry {
        fr: "contactez-nous",
        en: "contact us",
        de: "kontaktieren sie uns",
        es: "contáctenos",
        it: "contattaci",
        pt: "contacte-nos",
    },
    Entry {
        fr: "à propos",
        en: "about",
        de: "über uns",
        es: "acerca de",
        it: "chi siamo",
        pt: "sobre",
    },
    Entry {
        fr: "a propos",
        en: "about",
        de: "über uns",
        es: "acerca de",
        it: "chi siamo",
        pt: "sobre",
    },
    Entry {
        fr: "qui sommes-nous",
        en: "about us",
        de: "über uns",
        es: "sobre nosotros",
        it: "chi siamo",
        pt: "sobre nós",
    },
    Entry {
        fr: "blog",
        en: "blog",
        de: "blog",
        es: "blog",
        it: "blog",
        pt: "blog",
    },
    Entry {
        fr: "actualités",
        en: "news",
        de: "aktuelles",
        es: "noticias",
        it: "notizie",
        pt: "notícias",
    },
    Entry {
        fr: "boutique",
        en: "shop",
        de: "shop",
        es: "tienda",
        it: "negozio",
        pt: "loja",
    },
    Entry {
        fr: "panier",
        en: "cart",
        de: "warenkorb",
        es: "carrito",
        it: "carrello",
        pt: "carrinho",
    },
    Entry {
        fr: "tarifs",
        en: "pricing",
        de: "preise",
        es: "precios",
        it: "prezzi",
        pt: "preços",
    },
    Entry {
        fr: "services",
        en: "services",
        de: "leistungen",
        es: "servicios",
        it: "servizi",
        pt: "serviços",
    },
    Entry {
        fr: "équipe",
        en: "team",
        de: "team",
        es: "equipo",
        it: "team",
        pt: "equipa",
    },
    Entry {
        fr: "connexion",
        en: "sign in",
        de: "anmelden",
        es: "iniciar sesión",
        it: "accedi",
        pt: "entrar",
    },
    Entry {
        fr: "se connecter",
        en: "sign in",
        de: "anmelden",
        es: "iniciar sesión",
        it: "accedi",
        pt: "entrar",
    },
    Entry {
        fr: "déconnexion",
        en: "sign out",
        de: "abmelden",
        es: "cerrar sesión",
        it: "esci",
        pt: "sair",
    },
    Entry {
        fr: "inscription",
        en: "sign up",
        de: "registrieren",
        es: "registrarse",
        it: "registrati",
        pt: "registar",
    },
    Entry {
        fr: "rechercher",
        en: "search",
        de: "suchen",
        es: "buscar",
        it: "cerca",
        pt: "pesquisar",
    },
    Entry {
        fr: "mentions légales",
        en: "legal notice",
        de: "impressum",
        es: "aviso legal",
        it: "note legali",
        pt: "aviso legal",
    },
    Entry {
        fr: "politique de confidentialité",
        en: "privacy policy",
        de: "datenschutzerklärung",
        es: "política de privacidad",
        it: "informativa sulla privacy",
        pt: "política de privacidade",
    },
    Entry {
        fr: "conditions générales",
        en: "terms and conditions",
        de: "allgemeine geschäftsbedingungen",
        es: "términos y condiciones",
        it: "termini e condizioni",
        pt: "termos e condições",
    },
    Entry {
        fr: "conditions d'utilisation",
        en: "terms of use",
        de: "nutzungsbedingungen",
        es: "condiciones de uso",
        it: "condizioni d'uso",
        pt: "termos de utilização",
    },
    Entry {
        fr: "lire la suite",
        en: "read more",
        de: "weiterlesen",
        es: "leer más",
        it: "leggi di più",
        pt: "ler mais",
    },
    Entry {
        fr: "en savoir plus",
        en: "learn more",
        de: "mehr erfahren",
        es: "saber más",
        it: "scopri di più",
        pt: "saber mais",
    },
    Entry {
        fr: "voir plus",
        en: "see more",
        de: "mehr anzeigen",
        es: "ver más",
        it: "vedi di più",
        pt: "ver mais",
    },
    Entry {
        fr: "envoyer",
        en: "send",
        de: "senden",
        es: "enviar",
        it: "invia",
        pt: "enviar",
    },
    Entry {
        fr: "retour",
        en: "back",
        de: "zurück",
        es: "volver",
        it: "indietro",
        pt: "voltar",
    },
    Entry {
        fr: "fermer",
        en: "close",
        de: "schließen",
        es: "cerrar",
        it: "chiudi",
        pt: "fechar",
    },
    Entry {
        fr: "suivant",
        en: "next",
        de: "weiter",
        es: "siguiente",
        it: "avanti",
        pt: "seguinte",
    },
    Entry {
        fr: "précédent",
        en: "previous",
        de: "zurück",
        es: "anterior",
        it: "precedente",
        pt: "anterior",
    },
    Entry {
        fr: "télécharger",
        en: "download",
        de: "herunterladen",
        es: "descargar",
        it: "scarica",
        pt: "descarregar",
    },
    Entry {
        fr: "partager",
        en: "share",
        de: "teilen",
        es: "compartir",
        it: "condividi",
        pt: "partilhar",
    },
    Entry {
        fr: "catégories",
        en: "categories",
        de: "kategorien",
        es: "categorías",
        it: "categorie",
        pt: "categorias",
    },
    Entry {
        fr: "tous",
        en: "all",
        de: "alle",
        es: "todos",
        it: "tutti",
        pt: "todos",
    },
    Entry {
        fr: "nouveau",
        en: "new",
        de: "neu",
        es: "nuevo",
        it: "nuovo",
        pt: "novo",
    },
    Entry {
        fr: "gratuit",
        en: "free",
        de: "kostenlos",
        es: "gratis",
        it: "gratuito",
        pt: "gratuito",
    },
    Entry {
        fr: "faq",
        en: "faq",
        de: "faq",
        es: "preguntas frecuentes",
        it: "faq",
        pt: "perguntas frequentes",
    },
    Entry {
        fr: "newsletter",
        en: "newsletter",
        de: "newsletter",
        es: "boletín",
        it: "newsletter",
        pt: "newsletter",
    },
    Entry {
        fr: "plan du site",
        en: "sitemap",
        de: "sitemap",
        es: "mapa del sitio",
        it: "mappa del sito",
        pt: "mapa do site",
    },
];

fn field(entry: &Entry, lang: &str) -> Option<&'static str> {
    match base_lang(lang) {
        "fr" => Some(entry.fr),
        "en" => Some(entry.en),
        "de" => Some(entry.de),
        "es" => Some(entry.es),
        "it" => Some(entry.it),
        "pt" => Some(entry.pt),
        _ => None,
    }
}

fn base_lang(code: &str) -> &str {
    code.split(['-', '_']).next().unwrap_or(code)
}

/// Apply the source text's leading/all-caps casing to the dictionary target.
fn apply_casing(source: &str, target: &str) -> String {
    let trimmed = source.trim();
    if trimmed.is_empty() || target.is_empty() {
        return target.to_string();
    }
    let has_alpha = trimmed.chars().any(|c| c.is_alphabetic());
    if has_alpha
        && trimmed
            .chars()
            .filter(|c| c.is_alphabetic())
            .all(|c| c.is_uppercase())
    {
        return target.to_uppercase();
    }
    if trimmed.chars().next().is_some_and(|c| c.is_uppercase()) {
        let mut chars = target.chars();
        if let Some(first) = chars.next() {
            let mut out = first.to_uppercase().to_string();
            out.push_str(chars.as_str());
            return out;
        }
    }
    target.to_string()
}

/// Look up an exact short UI label in the glossary. Returns `None` for any text
/// not in the table (including all normal sentences and marked strings).
pub fn lookup(source_lang: &str, target_lang: &str, text: &str) -> Option<String> {
    if text.len() > 64 || text.contains('<') || text.contains('\n') {
        return None;
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    for entry in UI_ENTRIES {
        if field(entry, source_lang) == Some(lower.as_str()) {
            let target = field(entry, target_lang)?;
            let cased = apply_casing(trimmed, target);
            // Preserve surrounding whitespace if any.
            let prefix_len = text.len() - text.trim_start().len();
            let suffix_len = text.len() - text.trim_end().len();
            let mut out = String::with_capacity(prefix_len + cased.len() + suffix_len);
            out.push_str(&text[..prefix_len]);
            out.push_str(&cased);
            out.push_str(&text[text.len() - suffix_len..]);
            return Some(out);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_common_ui_labels_with_casing() {
        assert_eq!(lookup("fr", "en", "Accueil").as_deref(), Some("Home"));
        assert_eq!(lookup("fr", "de", "Accueil").as_deref(), Some("Startseite"));
        assert_eq!(lookup("fr", "en", "ACCUEIL").as_deref(), Some("HOME"));
        assert_eq!(
            lookup("fr", "de", "Mentions légales").as_deref(),
            Some("Impressum")
        );
        assert_eq!(
            lookup("en", "fr", "Read more").as_deref(),
            Some("Lire la suite")
        );
    }

    #[test]
    fn ignores_sentences_and_marked_text() {
        assert_eq!(
            lookup("fr", "en", "Bienvenue sur notre accueil chaleureux."),
            None
        );
        assert_eq!(lookup("fr", "en", "<1>Accueil</1>"), None);
    }
}
