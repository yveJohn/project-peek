use regex::Regex;
use std::sync::LazyLock;

static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b(authorization|proxy-authorization|cookie|set-cookie|x-api-key)["']?\s*[:=]\s*.*"#,
    )
    .unwrap()
});
static PAIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"(?i)([\w-]*(?:secret|password|passwd|token|api[_-]?key|private[_-]?key|credential|access[_-]?key))["']?\s*[:=]\s*(?:"[^"]*"|'[^']*'|[^\s,;&]+)"#).unwrap()
});
static BEARER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:bearer|basic)\s+[^\s,;]+").unwrap());
static URL_AUTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([a-zA-Z][a-zA-Z0-9+.-]*://)[^\s/@]+@").unwrap());
static ESCAPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap());

#[derive(Default)]
pub struct Redactor(Vec<String>);

impl Redactor {
    pub fn new(values: impl IntoIterator<Item = String>) -> Self {
        let mut values: Vec<String> = values
            .into_iter()
            .flat_map(|s| {
                s.lines()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect();
        values.sort_unstable_by_key(|s| std::cmp::Reverse(s.len()));
        values.dedup();
        Self(values)
    }

    /// Project output is always plain text. Remove common terminal control sequences first.
    pub fn line(&self, input: &str) -> String {
        let mut line = ESCAPE
            .replace_all(input, "")
            .chars()
            .filter(|c| !c.is_control() || *c == '\t')
            .collect::<String>();
        for value in &self.0 {
            line = line.replace(value, "[已隐藏]");
        }
        let line = HEADER.replace_all(&line, "$1: [已隐藏]");
        let line = PAIR.replace_all(&line, "$1=[已隐藏]");
        let line = BEARER.replace_all(&line, "[认证信息已隐藏]");
        URL_AUTH.replace_all(&line, "${1}[已隐藏]@").into_owned()
    }
}
