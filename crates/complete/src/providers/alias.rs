//! Shell aliases in command position (from shell integration).
use crate::parse::TokenKind;
use crate::provider::*;

pub struct Aliases;

impl CompletionProvider for Aliases {
    fn id(&self) -> &'static str {
        "alias"
    }
    fn latency(&self, _: &Request) -> Latency {
        Latency::Instant
    }
    fn applies(&self, req: &Request) -> bool {
        req.info.kind == TokenKind::Command && !req.ctx.aliases.is_empty()
    }
    fn complete(&self, req: &Request, _: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let items = req
            .ctx
            .aliases
            .iter()
            .map(|(name, value)| Candidate::new(name.clone(), Kind::Alias).describe(value.clone()))
            .collect();
        Ok(Some(Batch {
            source: self.id(),
            needle: req.info.current.value.clone(),
            replace: req.token_range(),
            items,
            weight: super::weight::ALIAS,
        }))
    }
}
