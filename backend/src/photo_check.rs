//! Looks at a photo before it is published, with OpenAI's moderation endpoint (free to use).
//!
//! * `OPENAI_API_KEY` set: every photo is sent there. A flagged photo is refused, and so is any
//!   photo that could not be checked (the service is down or slow): nothing goes public unseen.
//! * No key: photos are refused. Recipes without a photo are not affected.
//! * `PHOTO_CHECK=off`: photos are accepted unchecked. Only meant for working locally.
//!
//! What it covers: on images the model rates sexual content, violence, graphic violence and
//! self-harm. It does not rate sexual content involving minors, hate or illegal activity in
//! images. So a clean result is not a guarantee, and reports and review still matter.
//! Only the picture is sent: no text, no author, nothing that identifies the sender.

use crate::common::{Error, Res};
use serde::Deserialize;
use std::time::Duration;

const URL: &str = "https://api.openai.com/v1/moderations";
const MODEL: &str = "omni-moderation-latest";
const REFUSED: &str = "La foto no cumple las reglas de la comunidad. Prueba con otra o publica la receta sin foto.";
const NO_PHOTOS: &str = "Por ahora no se aceptan fotos. Publica la receta sin foto.";
const UNAVAILABLE: &str = "No pudimos revisar la foto en este momento. Intenta más tarde o publica sin foto.";

#[derive(Clone)]
pub enum PhotoCheck {
    /// Photos are accepted without looking at them.
    Off,
    /// Photos are not accepted.
    NoPhotos,
    Moderation {
        key: String,
        url: String,
        client: reqwest::Client,
    },
}

#[derive(Deserialize)]
struct Verdict {
    results: Vec<Scored>,
}

#[derive(Deserialize)]
struct Scored {
    flagged: bool,
    #[serde(default)]
    categories: std::collections::BTreeMap<String, bool>,
}

impl PhotoCheck {
    pub fn from_env() -> Self {
        let key = std::env::var("OPENAI_API_KEY").ok().map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
        if std::env::var("PHOTO_CHECK").is_ok_and(|v| v.eq_ignore_ascii_case("off")) {
            tracing::warn!("PHOTO_CHECK=off: photos are published without being checked");
            return Self::Off;
        }
        match key {
            Some(key) => Self::moderation(key, URL.into()),
            None => {
                tracing::warn!("OPENAI_API_KEY is not set: photos are not accepted");
                Self::NoPhotos
            }
        }
    }

    fn moderation(key: String, url: String) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .expect("the HTTP client builds with these options");
        Self::Moderation { key, url, client }
    }

    /// `jpeg_base64` is the photo as the app sent it. Returns an error if it must not be published.
    pub async fn check(&self, jpeg_base64: &str) -> Res<()> {
        let (key, url, client) = match self {
            Self::Off => return Ok(()),
            Self::NoPhotos => return Err(Error::Bad(NO_PHOTOS.into())),
            Self::Moderation { key, url, client } => (key, url, client),
        };

        let body = serde_json::json!({
            "model": MODEL,
            "input": [{ "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{}", jpeg_base64.trim()) } }],
        });
        let answer = client.post(url).bearer_auth(key).json(&body).send().await.and_then(|r| r.error_for_status());
        let verdict: Verdict = match answer {
            Ok(res) => res.json().await.map_err(|e| {
                tracing::error!("photo check: unreadable answer: {e}");
                Error::Unavailable(UNAVAILABLE)
            })?,
            Err(e) => {
                // The error text can carry the address but never the key or the picture.
                tracing::error!("photo check: the service did not answer: {}", e.without_url());
                return Err(Error::Unavailable(UNAVAILABLE));
            }
        };

        let Some(result) = verdict.results.first() else {
            tracing::error!("photo check: the answer had no result");
            return Err(Error::Unavailable(UNAVAILABLE));
        };
        if result.flagged {
            let hit: Vec<&str> = result.categories.iter().filter(|(_, on)| **on).map(|(name, _)| name.as_str()).collect();
            tracing::info!("photo refused by moderation: {hit:?}");
            return Err(Error::Bad(REFUSED.into()));
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn for_tests(url: String) -> Self {
        Self::moderation("test-key".into(), url)
    }
}
