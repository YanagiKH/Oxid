//! Reuse parser output only with the exact source object that produced it.
//! A build still discovers, opens and checks every input in canonical order.
use super::{ast, ModuleSyntax, ProjectSources, SourceFile, SourceFileId, SourceMap};
use std::{iter::Zip, vec::IntoIter};

pub(in crate::frontend) struct ModuleCache<S = ast::Program> {
    previous: Option<Zip<IntoIter<SourceFile>, IntoIter<S>>>,
    nodes: [usize; 256],
    complete: bool,
    parsed: usize,
    reused: usize,
}

impl Default for ModuleCache {
    fn default() -> Self {
        Self {
            previous: None,
            nodes: [0; 256],
            complete: false,
            parsed: 0,
            reused: 0,
        }
    }
}

impl ModuleCache {
    pub(in crate::frontend) fn begin(&mut self) {
        // A failed load might have consumed only a prefix of the last build.
        if !self.complete {
            self.previous = None;
        }
        self.complete = false;
        self.parsed = 0;
        self.reused = 0;
    }

    pub(in crate::frontend) fn retain(&mut self, project: ProjectSources) {
        debug_assert_eq!(project.programs.len(), self.parsed + self.reused);
        self.previous = Some(project.sources.into_files().zip(project.programs));
        self.complete = true;
    }

    pub(in crate::frontend) fn counts(&self) -> (usize, usize) {
        (self.parsed, self.reused)
    }
}

impl<S: ModuleSyntax> ModuleCache<S> {
    pub(super) fn record(&mut self, file: SourceFileId, nodes: usize) {
        self.nodes[file.0] = nodes;
        self.parsed += 1;
    }

    pub(super) fn take(
        &mut self,
        sources: &mut SourceMap,
        file: SourceFileId,
        token_limit: usize,
        node_limit: usize,
    ) -> Option<(S, usize, usize)> {
        // Advance on every module, including misses. Never rebase a span to
        // a different preorder position or reuse an editor-only token tape.
        let (old, program) = self.previous.as_mut()?.next()?;
        let tokens = program.ordinary()?.tokens.len().checked_sub(1)?;
        let nodes = self.nodes[file.0];
        if tokens > token_limit || nodes > node_limit || !sources.restore_identical(file, old) {
            return None;
        }
        self.reused += 1;
        Some((program, tokens, nodes))
    }
}
