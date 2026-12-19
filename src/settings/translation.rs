use crate::contracts::{AppError, AppResult, ErrorKind};
use crate::settings::AppSettings;
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

const SYSTEM_PROMPT: &str = "Translate the user text into {language}. Keep names, numbers, \
                              placeholders and formatting. Answer with the translation only.";

/// Whether a translation API base is acceptable.
///
/// Remote endpoints must use https so keys never travel in clear text. A
/// loopback endpoint may use http because the request never leaves the
/// machine, which is what local translation models usually expose.
pub fn valid_translation_base(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    if value.starts_with("https://") {
        return true;
    }
    let Some(rest) = value.strip_prefix("http://") else {
        return false;
    };
    if let Some(rest) = rest.strip_prefix('[') {
        return rest.starts_with("::1]");
    }
    matches!(
        rest.split(['/', ':']).next().unwrap_or_default(),
        "127.0.0.1" | "localhost"
    )
}

/// A translation provider that speaks the OpenAI chat completion shape.
///
/// The Workshop translation path and the settings page both use it, so the
/// persisted API base, key and model always have a consumer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenAiTranslator {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

impl OpenAiTranslator {
    pub fn from_settings(settings: &AppSettings) -> AppResult<Self> {
        let base_url = settings.translation_api_base.trim().trim_end_matches('/');
        if base_url.is_empty() {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "翻译服务未配置 API 地址 / Translation API base is not configured",
            ));
        }
        if !valid_translation_base(base_url) {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "翻译 API 地址必须使用 https（本机回环可用 http） / Translation API base must use https (http is allowed on loopback)",
            ));
        }
        let api_key = settings.translation_api_key.trim();
        if api_key.is_empty() {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "翻译服务未配置 API 密钥 / Translation API key is not configured",
            ));
        }
        let model = settings.translation_model.trim();
        if model.is_empty() {
            return Err(AppError::new(
                ErrorKind::InvalidData,
                "翻译服务未配置模型 / Translation model is not configured",
            ));
        }
        Ok(Self {
            base_url: base_url.to_string(),
            api_key: api_key.to_string(),
            model: model.to_string(),
        })
    }

    /// The chat completion endpoint derived from the configured base URL.
    pub fn endpoint(&self) -> String {
        if self.base_url.ends_with("/chat/completions") {
            self.base_url.clone()
        } else {
            format!("{}/chat/completions", self.base_url)
        }
    }

    /// Translate one chunk of text into `target_language`.
    pub fn translate(
        &self,
        text: &str,
        target_language: &str,
        proxy: Option<&str>,
    ) -> AppResult<String> {
        if text.trim().is_empty() {
            return Ok(text.to_owned());
        }
        let body = json!({
            "model": self.model,
            "temperature": 0.2,
            "messages": [
                {
                    "role": "system",
                    "content": SYSTEM_PROMPT.replace("{language}", target_language),
                },
                { "role": "user", "content": text },
            ],
        });
        let response = self.post(&body, proxy)?;
        parse_translation(&response)
    }

    fn post(&self, body: &Value, proxy: Option<&str>) -> AppResult<Value> {
        let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
        let mut command = Command::new(curl);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        command.args([
            "--disable",
            "--silent",
            "--show-error",
            "--location",
            "--max-redirs",
            "3",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--fail-with-body",
            "--connect-timeout",
            "5",
            "--max-time",
            "30",
            "--header",
            "Content-Type: application/json",
            "--header",
            &format!("Authorization: Bearer {}", self.api_key),
            "--data-binary",
            "@-",
        ]);
        if let Some(proxy) = proxy.map(str::trim).filter(|value| !value.is_empty()) {
            command.arg("--proxy").arg(proxy);
        }
        command.arg(&self.endpoint());
        let mut child = command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|error| AppError::io("Run the translation client", error))?;
        if let Some(stdin) = child.stdin.as_mut() {
            use std::io::Write;
            let payload =
                serde_json::to_vec(body).map_err(|error| AppError::io("序列化翻译请求", error))?;
            stdin
                .write_all(&payload)
                .map_err(|error| AppError::io("发送翻译请求", error))?;
        }
        let output = child
            .wait_with_output()
            .map_err(|error| AppError::io("等待翻译响应", error))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stderr = stderr.replace(&self.api_key, "***");
            let detail = stderr.trim().lines().next().unwrap_or("").to_string();
            return Err(AppError::new(
                ErrorKind::Network,
                if detail.is_empty() {
                    "翻译服务不可用 / Translation service unavailable".to_string()
                } else {
                    format!("翻译服务不可用 / Translation service unavailable: {detail}")
                },
            ));
        }
        serde_json::from_slice(&output.stdout).map_err(|error| {
            AppError::new(
                ErrorKind::InvalidData,
                format!("翻译响应无法解析 / Translation response is not valid JSON: {error}"),
            )
        })
    }
}

/// Pull the translated text out of an OpenAI style chat completion response.
pub fn parse_translation(response: &Value) -> AppResult<String> {
    let content = response["choices"][0]["message"]["content"]
        .as_str()
        .or_else(|| response["choices"][0]["text"].as_str())
        .ok_or_else(|| {
            AppError::new(
                ErrorKind::InvalidData,
                "翻译响应缺少文本 / Translation response has no text",
            )
        })?;
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err(AppError::new(
            ErrorKind::InvalidData,
            "翻译响应缺少文本 / Translation response has no text",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Translate a short sample so the settings page can verify the credentials.
pub fn test_translation(settings: &AppSettings) -> AppResult<String> {
    super::content_translation::translate_sample(settings)
}

/// Cache directory used for translation results.
pub fn translation_cache_dir(cache_root: &Path) -> std::path::PathBuf {
    cache_root.join("workshop-translations")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translator_requires_https_base_and_key() {
        let mut settings = AppSettings::default();
        settings.translation_engine = "openai".into();
        assert_eq!(
            OpenAiTranslator::from_settings(&settings).unwrap_err().kind,
            ErrorKind::InvalidData
        );
        settings.translation_api_base = "http://api.example.com/v1".into();
        settings.translation_api_key = "sk-test".into();
        assert_eq!(
            OpenAiTranslator::from_settings(&settings).unwrap_err().kind,
            ErrorKind::InvalidData
        );
        settings.translation_api_base = "https://api.example.com/v1".into();
        assert_eq!(
            OpenAiTranslator::from_settings(&settings).unwrap_err().kind,
            ErrorKind::InvalidData
        );
        settings.translation_model = "local-model".into();
        let translator = OpenAiTranslator::from_settings(&settings).unwrap();
        assert_eq!(
            translator.endpoint(),
            "https://api.example.com/v1/chat/completions"
        );
        assert_eq!(translator.model, "local-model");
    }

    #[test]
    fn translator_accepts_a_full_endpoint_and_custom_model() {
        let mut settings = AppSettings::default();
        settings.translation_api_base = "https://api.example.com/v1/chat/completions".into();
        settings.translation_api_key = "sk-test".into();
        settings.translation_model = "third-party-model".into();
        let translator = OpenAiTranslator::from_settings(&settings).unwrap();
        assert_eq!(
            translator.endpoint(),
            "https://api.example.com/v1/chat/completions"
        );
        assert_eq!(translator.model, "third-party-model");
    }

    #[test]
    fn responses_are_read_from_the_chat_message() {
        let response = json!({"choices": [{"message": {"content": "  你好  "}}]});
        assert_eq!(parse_translation(&response).unwrap(), "你好");
        let legacy = json!({"choices": [{"text": "hello"}]});
        assert_eq!(parse_translation(&legacy).unwrap(), "hello");
        assert_eq!(
            parse_translation(&json!({"choices": []})).unwrap_err().kind,
            ErrorKind::InvalidData
        );
    }

    #[test]
    fn loopback_translation_endpoints_may_use_http() {
        assert!(valid_translation_base("https://api.example.com/v1"));
        assert!(valid_translation_base("http://127.0.0.1:8080/v1"));
        assert!(valid_translation_base("http://localhost:11434/v1"));
        assert!(valid_translation_base("http://[::1]:8080/v1"));
        assert!(!valid_translation_base("http://api.example.com/v1"));
        assert!(!valid_translation_base("ftp://127.0.0.1"));
        assert!(!valid_translation_base(""));
    }
}
