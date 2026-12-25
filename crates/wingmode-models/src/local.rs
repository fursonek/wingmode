//! Finds the model servers that run on this computer.

use std::time::Duration;

use crate::openai_compat::{OpenAiCompat, OpenAiCompatConfig, Served};

/// Where model servers wait when nobody told them otherwise.
const PLACES: [&str; 3] = [
    // Ollama
    "http://localhost:11434/v1",
    // Strata, PolyStrata, llama-server
    "http://127.0.0.1:8080/v1",
    // LM Studio
    "http://127.0.0.1:1234/v1",
];
/// A server on this computer answers at once; Windows takes seconds to say that there is none.
const PATIENCE: Duration = Duration::from_millis(700);

/// A model server that answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// What to put into the settings.
    pub url: String,
    pub models: Vec<Served>,
}

impl Found {
    /// What it has, in a few words: the name of its model, or how many there are.
    pub fn offers(&self) -> String {
        let mut own = self.models.iter().filter(|m| m.alias_of.is_none());
        match (own.next(), own.count()) {
            (Some(only), 0) => only.id.clone(),
            (_, more) => format!("{} models", more + 1),
        }
    }
}

/// The part of an address that tells two servers on this computer apart.
fn port(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split('/').next().unwrap_or(rest);
    host.rsplit_once(':').map_or("80", |(_, p)| p)
}

/// The servers at the usual places, except the one at `known`. Nothing is sent to them but the
/// question which models they have: no key and no picture.
pub async fn find(known: &str) -> Vec<Found> {
    let here = known.contains("://localhost") || known.contains("://127.0.0.1");
    let places = PLACES.into_iter();
    look_at(places.filter(|p| !here || port(p) != port(known))).await
}

async fn look_at(places: impl IntoIterator<Item = &str>) -> Vec<Found> {
    let mut found = Vec::new();
    for url in places {
        let server = OpenAiCompat::new(OpenAiCompatConfig {
            name: "Local".into(),
            base_url: url.into(),
            api_key: None,
            model: String::new(),
            effort: String::new(),
            timeout: PATIENCE,
        });
        // Something else may live at this port: only a list with models in it counts.
        if let Ok(server) = server
            && let Ok(models) = server.list_models_within(PATIENCE).await
            && !models.is_empty()
        {
            found.push(Found {
                url: url.into(),
                models,
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    #[tokio::test]
    async fn only_model_servers_are_found() {
        let models = MockServer::start().await;
        Mock::given(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [
                { "id": "a-coder", "architecture": { "input_modalities": ["text"] } },
                { "id": "b-vision", "architecture": { "input_modalities": ["text", "image"] } },
            ] })))
            .mount(&models)
            .await;
        let website = MockServer::start().await;
        Mock::given(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_string("<h1>Hello</h1>"))
            .mount(&website)
            .await;
        let (yes, no) = (
            format!("{}/v1", models.uri()),
            format!("{}/v1", website.uri()),
        );
        let found = look_at([no.as_str(), "http://127.0.0.1:9/v1", yes.as_str()]).await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].url, yes);
        assert_eq!(found[0].offers(), "2 models");
    }

    #[test]
    fn servers_are_told_apart_by_their_port() {
        assert_eq!(port("http://127.0.0.1:8080/v1"), "8080");
        assert_eq!(port("localhost:1234"), "1234");
        assert_eq!(port("http://localhost/v1"), "80");
    }
}
