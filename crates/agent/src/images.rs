//! Text-to-image requests use their own model, outside the conversation. Only inline
//! results are accepted. A URL in the response never starts a second request.
use std::io::Read;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use crate::{ApiKind, Provider, http::Http};

const MAX_REPLY: u64 = 16 * 1024 * 1024;

#[derive(Debug, PartialEq)]
pub enum Error {
    NoModel,
    Prompt,
    Endpoint,
    Request,
    Status(u16),
    Large,
    NoImage,
}

#[derive(Deserialize)]
struct Answer {
    data: Vec<Image>,
}

#[derive(Deserialize)]
struct Image {
    b64_json: String,
}

impl Provider {
    pub fn offers_images(&self) -> bool {
        self.kind == ApiKind::OpenAiCompletions && self.ready() && !self.image_model.trim().is_empty()
    }

    /// Request one base64 image. The caller validates and imports it with `image.place`.
    /// Never surface the server's raw error body, which can echo the prompt or key.
    pub fn generate_image(&self, prompt: &str) -> Result<String, Error> {
        if !self.offers_images() {
            return Err(Error::NoModel);
        }
        let prompt = prompt.trim();
        if prompt.is_empty() || prompt.chars().count() > 4000 {
            return Err(Error::Prompt);
        }
        let endpoint = format!("{}/images/generations", self.base_url.trim_end_matches('/'));
        let uri = endpoint.parse::<ureq::http::Uri>().map_err(|_| Error::Endpoint)?;
        let local = matches!(uri.host(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if !(uri.scheme_str() == Some("https") || (local && uri.scheme_str() == Some("http")))
            || uri.query().is_some()
            || uri.authority().is_none_or(|a| a.as_str().contains('@'))
        {
            return Err(Error::Endpoint);
        }
        let mut headers = Vec::new();
        if !self.api_key.is_empty() {
            headers.push(("Authorization", format!("Bearer {}", self.api_key)));
        }
        let model = self.image_model.trim();
        let mut body = json!({"model": model, "prompt": prompt, "n": 1, "size": "1024x1024"});
        // These endpoints default to a URL. Newer image models always return inline
        // bytes and may reject the response_format parameter.
        if matches!(model, "dall-e-2" | "dall-e-3") {
            body["response_format"] = json!("b64_json");
        }
        let reply = Http::with_deadline(Duration::from_secs(120)).post(&endpoint, &headers, &body).map_err(|_| Error::Request)?;
        if !(200..300).contains(&reply.status) {
            return Err(Error::Status(reply.status));
        }
        let mut bytes = Vec::new();
        reply.body.take(MAX_REPLY + 1).read_to_end(&mut bytes).map_err(|_| Error::Request)?;
        if bytes.len() as u64 > MAX_REPLY {
            return Err(Error::Large);
        }
        let answer: Answer = serde_json::from_slice(&bytes).map_err(|_| Error::NoImage)?;
        answer.data.into_iter().next().map(|i| i.b64_json).filter(|s| !s.is_empty()).ok_or(Error::NoImage)
    }
}
