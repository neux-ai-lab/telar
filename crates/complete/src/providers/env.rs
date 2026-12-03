//! `$NAME` / `${NAME}` completion from exported variable names (never values).
use crate::parse::TokenKind;
use crate::provider::*;

pub struct EnvVars;

impl CompletionProvider for EnvVars {
    fn id(&self) -> &'static str {
        "env"
    }
    fn latency(&self, _: &Request) -> Latency {
        Latency::Instant
    }
    fn applies(&self, req: &Request) -> bool {
        req.info.kind == TokenKind::Variable
    }
    fn complete(&self, req: &Request, _: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let Some((range, braced)) = req.info.variable.clone() else {
            return Ok(None);
        };
        let names: Vec<String> = if req.ctx.env_names.is_empty() {
            // Without integration, fall back to Telar's own environment names.
            std::env::vars_os()
                .filter_map(|(k, _)| k.into_string().ok())
                .collect()
        } else {
            req.ctx.env_names.to_vec()
        };
        let items = names
            .into_iter()
            .filter(|n| !n.starts_with("TELAR_HOOK"))
            .map(|name| {
                let mut c = Candidate::new(name.clone(), Kind::Variable);
                c.display = format!("${name}");
                c.replacement = if braced { format!("{name}}}") } else { name };
                c.append_space = false;
                c
            })
            .collect();
        Ok(Some(Batch {
            source: self.id(),
            needle: format!("${}", &req.line[range.clone()]),
            replace: range,
            items,
            weight: super::weight::ENV,
        }))
    }
}
