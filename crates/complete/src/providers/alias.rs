//! Aliases, function names and literal Fish abbreviations from the live shell.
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
        req.info.kind == TokenKind::Command
            && !(req.ctx.aliases.is_empty()
                && req.ctx.functions.is_empty()
                && req.ctx.abbreviations.is_empty())
    }
    fn complete(&self, req: &Request, _: &Cancellation) -> anyhow::Result<Option<Batch>> {
        let aliases = req
            .ctx
            .aliases
            .iter()
            .filter(|(name, _)| !req.ctx.abbreviations.contains_key(*name))
            .map(|(name, value)| Candidate::new(name.clone(), Kind::Alias).describe(value.clone()));
        let functions = req
            .ctx
            .functions
            .iter()
            .filter(|name| {
                (!name.starts_with('_') || req.info.current.value.starts_with('_'))
                    && !req.ctx.aliases.contains_key(*name)
                    && !req.ctx.abbreviations.contains_key(*name)
            })
            .map(|name| Candidate::new(name.clone(), Kind::Command).group("Shell functions"));
        let abbreviations = req.ctx.abbreviations.iter().map(|(name, expansion)| {
            let mut candidate = Candidate::new(expansion.clone(), Kind::Alias)
                .group("Abbreviations")
                .describe(expansion.clone());
            candidate.display.clone_from(name);
            candidate.filter = Some(name.clone());
            candidate
        });
        let items = aliases.chain(functions).chain(abbreviations).collect();
        Ok(Some(Batch {
            source: self.id(),
            needle: req.info.current.value.clone(),
            replace: req.token_range(),
            items,
            weight: super::weight::ALIAS,
        }))
    }
}
