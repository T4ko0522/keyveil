//! Read only routing options for the selected harness. Never probe credentials.
use super::{Identity, Source};

pub(super) enum Route {
    Codex(Box<super::codex::Launch>),
    Environment,
    Explicit(Option<Service>),
}

pub(super) fn infer(id: &mut Identity, route: Route, get: impl Fn(&str) -> Option<String>) {
    if !matches!(id.harness.source, Source::Detected | Source::Inferred) {
        return;
    }
    let candidate = match id.harness.value.as_deref() {
        Some("codex") if id.harness.source == Source::Detected => match route {
            Route::Codex(launch) => super::codex::resolve(id, &get, *launch),
            Route::Environment => super::codex::resolve(id, &get, Default::default()),
            _ => None,
        },
        Some("gemini") => gemini(&get, id.harness.source == Source::Detected),
        Some("antigravity") if id.harness.source == Source::Detected => {
            match (
                get("CLOUD_CODE_URL").filter(|s| !s.is_empty()),
                get("GOOGLE_GEMINI_BASE_URL").filter(|s| !s.is_empty()),
            ) {
                (Some(a), Some(b)) if endpoint(&a) != endpoint(&b) => None,
                (a, b) => managed(a.or(b), "google"),
            }
        }
        Some("cursor") if id.harness.source == Source::Detected => match route {
            Route::Explicit(service) => service,
            Route::Codex(_) => None,
            Route::Environment => managed(get("CURSOR_API_ENDPOINT"), "cursor"),
        },
        _ => None,
    };
    if let Some(service) = candidate {
        id.provider.value = Some(service.into());
        id.provider.source = Source::Inferred;
    }
}

type Service = &'static str;
fn managed(url: Option<String>, default: Service) -> Option<Service> {
    match url.as_deref() {
        None | Some("") => Some(default),
        Some(url) => endpoint(url),
    }
}

pub(super) fn endpoint(url: &str) -> Option<Service> {
    let uri = url.parse::<http::Uri>().ok()?;
    if uri.scheme_str()? != "https" || uri.authority()?.as_str().contains('@') {
        return None;
    }
    match uri.host()?.to_ascii_lowercase().as_str() {
        "api2.cursor.sh" | "api.cursor.com" => Some("cursor"),
        "daily-cloudcode-pa.googleapis.com"
        | "cloudcode-pa.googleapis.com"
        | "businessaicode.googleapis.com" => Some("google"),
        "api.anthropic.com" => Some("anthropic"),
        "generativelanguage.googleapis.com" => Some("google"),
        "aiplatform.googleapis.com" => Some("vertex"),
        "openrouter.ai" => Some("openrouter"),
        "api.openai.com" | "chatgpt.com" => Some("openai"),
        "api.deepseek.com" => Some("deepseek"),
        "api.moonshot.ai" | "api.moonshot.cn" | "api.kimi.ai" | "api.kimi.com" => {
            Some("moonshotai")
        }
        "api.z.ai" => Some("zai"),
        "api.xiaomimimo.com" => Some("xiaomi"),
        "api.minimax.io" | "api.minimax.cn" => Some("minimax"),
        "integrate.api.nvidia.com" => Some("nvidia"),
        "dashscope.aliyuncs.com" | "dashscope-intl.aliyuncs.com" => Some("alibaba"),
        "opencode.ai" => Some("opencode"),
        "api.x.ai" => Some("xai"),
        "api.groq.com" => Some("groq"),
        "api.mistral.ai" => Some("mistral"),
        "api.githubcopilot.com" => Some("github-copilot"),
        "ai-gateway.vercel.sh" => Some("vercel-ai-gateway"),
        "api.cerebras.ai" => Some("cerebras"),
        "api.together.xyz" => Some("togetherai"),
        _ => None,
    }
}

fn gemini(get: &impl Fn(&str) -> Option<String>, detected: bool) -> Option<Service> {
    let vertex = get("GOOGLE_GENAI_USE_VERTEXAI").as_deref() == Some("true");
    let key = if vertex {
        "GOOGLE_VERTEX_BASE_URL"
    } else {
        "GOOGLE_GEMINI_BASE_URL"
    };
    match get(key).as_deref() {
        None | Some("") => {
            if vertex {
                Some("vertex")
            } else {
                detected.then_some("google")
            }
        }
        Some(url) => endpoint(url),
    }
}
