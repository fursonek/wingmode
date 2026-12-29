//! The services and models Wingmode offers, with what they charge. Ids and prices were checked
//! against each service's own pages on 2026-12-21; any other model id can be typed in.

use wingmode_config::Secret;
use wingmode_core::Price;

/// A model offered by name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelInfo {
    pub id: &'static str,
    /// The name people know, as in "Claude Haiku 5.5".
    pub name: &'static str,
    /// What it is good for.
    pub note: &'static str,
    /// `None` for models that run on the person's own computer or are part of a plan.
    pub price: Option<Price>,
}

/// A service that runs models.
#[derive(Debug, Clone, Copy)]
pub struct ProviderInfo {
    pub id: &'static str,
    pub name: &'static str,
    /// One word for a switch.
    pub seg: &'static str,
    /// Empty for Claude: its SDK and Claude Code know the address.
    pub base_url: &'static str,
    /// The first one is the default.
    pub models: &'static [ModelInfo],
    pub needs_key: bool,
    /// Where a key comes from.
    pub key_page: &'static str,
}

const fn price(input: f64, cached_input: f64, output: f64) -> Option<Price> {
    Some(Price {
        input,
        cached_input,
        output,
    })
}

const fn model(
    id: &'static str,
    name: &'static str,
    note: &'static str,
    price: Option<Price>,
) -> ModelInfo {
    ModelInfo {
        id,
        name,
        note,
        price,
    }
}

pub const PROVIDERS: [ProviderInfo; 6] = [
    ProviderInfo {
        id: "claude",
        name: "Claude",
        seg: "Claude",
        base_url: "",
        models: &[
            model(
                "claude-haiku-5-5",
                "Claude Haiku 5.5",
                "fastest",
                price(0.10, 0.01, 0.50),
            ),
            model(
                "claude-sonnet-5-6",
                "Claude Sonnet 5.6",
                "balanced",
                price(2.0, 0.10, 10.0),
            ),
            model(
                "claude-opus-5-6",
                "Claude Opus 5.6",
                "most capable",
                price(4.0, 0.20, 20.0),
            ),
        ],
        needs_key: true,
        key_page: "platform.claude.com",
    },
    ProviderInfo {
        id: "claude-code",
        name: "Claude subscription",
        seg: "Claude plan",
        base_url: "",
        // Claude Code's own names for the newest of each.
        models: &[
            model("haiku", "Claude Haiku", "fastest", None),
            model("sonnet", "Claude Sonnet", "balanced", None),
            model("opus", "Claude Opus", "most capable", None),
        ],
        needs_key: false,
        key_page: "",
    },
    ProviderInfo {
        id: "openai",
        name: "OpenAI",
        seg: "OpenAI",
        base_url: "https://api.openai.com/v1",
        models: &[
            model(
                "gpt-6-luna",
                "GPT-6 Luna",
                "fastest",
                price(0.10, 0.01, 0.50),
            ),
            model(
                "gpt-6.1-terra",
                "GPT-6.1 Terra",
                "balanced",
                price(1.0, 0.05, 5.0),
            ),
            model(
                "gpt-6.2-sol",
                "GPT-6.2 Sol",
                "most capable",
                price(2.0, 0.10, 10.0),
            ),
        ],
        needs_key: true,
        key_page: "platform.openai.com",
    },
    ProviderInfo {
        id: "gemini",
        name: "Gemini",
        seg: "Gemini",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        models: &[
            model(
                "gemini-3.5-flash-lite",
                "Gemini 3.5 Flash-Lite",
                "fastest",
                price(0.30, 0.03, 2.50),
            ),
            model(
                "gemini-3.8-flash",
                "Gemini 3.8 Flash",
                "balanced",
                // The price from 1 January 2027; half of it until then.
                price(1.50, 0.15, 7.50),
            ),
            model(
                "gemini-4-hydrogen",
                "Gemini 4 Hydrogen",
                "most capable",
                price(1.50, 0.075, 7.50),
            ),
        ],
        needs_key: true,
        key_page: "aistudio.google.com",
    },
    ProviderInfo {
        id: "openrouter",
        name: "OpenRouter",
        seg: "OpenRouter",
        base_url: "https://openrouter.ai/api/v1",
        models: &[
            model(
                "anthropic/claude-haiku-5.5",
                "Claude Haiku 5.5",
                "fastest",
                price(0.10, 0.01, 0.50),
            ),
            model(
                "openai/gpt-6-luna",
                "GPT-6 Luna",
                "fast",
                price(0.10, 0.01, 0.50),
            ),
            model(
                "anthropic/claude-sonnet-5.6",
                "Claude Sonnet 5.6",
                "balanced",
                price(2.0, 0.10, 10.0),
            ),
        ],
        needs_key: true,
        key_page: "openrouter.ai/keys",
    },
    ProviderInfo {
        id: "local",
        name: "Local",
        seg: "Local",
        base_url: "http://localhost:11434/v1",
        models: &[
            model(
                "qwen3-vl:8b",
                "Qwen3-VL 8B",
                "for 8-12 GB of video memory",
                None,
            ),
            model(
                "qwen3.8:27b",
                "Qwen 3.8 27B",
                "for 24 GB of video memory",
                None,
            ),
            model(
                "qwen4:35b-a3b",
                "Qwen 4 35B",
                "for 40 GB of memory or more",
                None,
            ),
        ],
        needs_key: false,
        key_page: "",
    },
];

/// Model ids this app once offered, and what replaced them in the same line.
const RETIRED: [(&str, &str); 6] = [
    ("claude-sonnet-5-5", "claude-sonnet-5-6"),
    ("claude-opus-5-5", "claude-opus-5-6"),
    ("gpt-4.1-mini", "gpt-6-luna"),
    ("gemini-2.5-flash", "gemini-3.5-flash-lite"),
    ("anthropic/claude-haiku-4.5", "anthropic/claude-haiku-5.5"),
    ("qwen2.5vl:7b", "qwen3-vl:8b"),
];

/// The id that took over from `id`, or `id` itself.
pub fn current(id: &str) -> &str {
    RETIRED
        .iter()
        .find(|(old, _)| *old == id)
        .map_or(id, |(_, new)| new)
}

impl ProviderInfo {
    pub fn default_model(&self) -> &'static str {
        self.models[0].id
    }

    pub fn model(&self, id: &str) -> Option<&'static ModelInfo> {
        self.models.iter().find(|m| m.id == id)
    }
}

/// The provider with this id; Claude when there is none.
pub fn provider(id: &str) -> &'static ProviderInfo {
    PROVIDERS
        .iter()
        .find(|p| p.id == id)
        .unwrap_or(&PROVIDERS[0])
}

/// The id of the provider a person means by `word`.
pub fn id_from_word(word: &str) -> Option<&'static str> {
    PROVIDERS
        .iter()
        .map(|p| p.id)
        .find(|id| id.eq_ignore_ascii_case(word))
        .or_else(|| Secret::from_word(word).map(Secret::name))
}

/// The name people know a model by, or its id.
pub fn name_of(model: &str) -> &str {
    PROVIDERS
        .iter()
        .find_map(|p| p.model(model))
        .map_or(model, |m| m.name)
}

/// What a model charges, if Wingmode knows.
pub fn price_of(model: &str) -> Option<Price> {
    PROVIDERS
        .iter()
        .find_map(|p| p.model(model))
        .and_then(|m| m.price)
}

/// Models trained to point in thousandths of the picture instead of its pixels. Qwen 2.5 and
/// earlier point in pixels. Mistral says so in its guide to Large 4; its Mistral 5 is taken to
/// do the same. Ornith and Tiel are made from Qwen 3.
pub fn points_in_thousandths(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    let name = m.rsplit('/').next().unwrap_or(&m);
    [
        "gemini",
        "qwen3",
        "qwen-3",
        "qwen4",
        "qwen-4",
        "glm-",
        "mistral-large-4",
        "mistral-5",
        "nemochonk",
        "ornith",
        "tiel",
    ]
    .iter()
    .any(|p| name.starts_with(p))
}

/// Whether an address is Ollama's, by its port.
pub fn is_ollama(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/')
        .next()
        .is_some_and(|h| h.ends_with(":11434"))
}

/// Whether an address is this computer or the home network, where nothing leaves for the
/// internet.
pub fn is_local(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    let host = host.to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(a)) => a.is_loopback() || a.is_private() || a.is_link_local(),
        Ok(std::net::IpAddr::V6(a)) => {
            a.is_loopback() || a.is_unique_local() || a.is_unicast_link_local()
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_ids_lead_to_offered_ones() {
        for (old, new) in RETIRED {
            assert_eq!(current(old), new);
            assert!(PROVIDERS.iter().any(|p| p.model(new).is_some()), "{new}");
            assert!(PROVIDERS.iter().all(|p| p.model(old).is_none()), "{old}");
        }
        assert_eq!(current("my-own-model"), "my-own-model");
    }

    #[test]
    fn prices() {
        let p = price_of("claude-haiku-5-5").unwrap();
        let c = p.cost(wingmode_core::Usage {
            input_tokens: 2000,
            output_tokens: 100,
            cached_input_tokens: 1000,
        });
        assert!((c - (1000.0 * 0.1 + 1000.0 * 0.01 + 100.0 * 0.5) / 1e6).abs() < 1e-12);
        assert!(price_of("qwen3.8:27b").is_none());
        assert!(price_of("something else").is_none());
    }

    #[test]
    fn who_points_in_thousandths() {
        for m in [
            "gemini-3.8-flash",
            "google/gemini-4-hydrogen",
            "qwen3.8:27b",
            "qwen/qwen4-max",
            "z-ai/glm-5.4",
            "mistralai/mistral-large-4",
            "nemochonk-nano-95b-a7b-compact",
            "mistralai/NemoChonk-Nano-95B-A7B-Preview",
            "ornith-1.5-35b-a3b",
        ] {
            assert!(points_in_thousandths(m), "{m}");
        }
        for m in [
            "claude-haiku-5-5",
            "gpt-6-luna",
            "qwen2.5vl:7b",
            "openai/gpt-6-luna",
            "mistral-small3.2:24b",
        ] {
            assert!(!points_in_thousandths(m), "{m}");
        }
    }

    #[test]
    fn ollama_is_known_by_its_port() {
        assert!(is_ollama(provider("local").base_url));
        assert!(is_ollama("http://192.168.1.20:11434"));
        assert!(!is_ollama("http://127.0.0.1:8080/v1"));
        assert!(!is_ollama("http://127.0.0.1:8080/:11434"));
    }

    #[test]
    fn local_addresses() {
        for u in [
            "http://localhost:11434/v1",
            "http://127.0.0.1:8080",
            "http://[::1]:1234/v1",
            "http://192.168.1.20:11434/v1",
            "http://gpu-box.local:8000/v1",
            "http://10.0.0.5/v1",
        ] {
            assert!(is_local(u), "{u}");
        }
        for u in [
            "https://api.openai.com/v1",
            "https://localhost.evil.com/v1",
            "https://localhost@evil.com/v1",
            "https://8.8.8.8/v1",
            "https://notlocalhost/v1",
        ] {
            assert!(!is_local(u), "{u}");
        }
    }
}
