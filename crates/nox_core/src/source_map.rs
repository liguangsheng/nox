use crate::{lexer, parse, Diagnostic, Module, ModuleSource, SourceLocation, Span};

pub(crate) struct SourceMap {
    imports: Vec<(usize, ModuleSource)>,
    next_offset: usize,
}

impl SourceMap {
    pub(crate) fn new(entry: &str) -> Self {
        Self {
            imports: Vec::new(),
            next_offset: entry.len() + 1,
        }
    }

    pub(crate) fn parse_import(&mut self, source: ModuleSource) -> Result<Module, Diagnostic> {
        // Reserve disjoint ranges, including a distinct offset for each file's EOF.
        let offset = self.next_offset;
        self.next_offset += source.text.len() + 1;
        let tokens = lexer::lex(&source.text);
        self.imports.push((offset, source));
        let mut tokens = tokens.map_err(|mut error| {
            error.span = error.span.shifted(offset);
            error
        })?;
        lexer::shift_tokens(&mut tokens, offset);
        parse(tokens)
    }

    pub(crate) fn local_span(&self, span: Span) -> Span {
        self.import_at(span)
            .map_or(span, |(offset, _)| span.unshifted(offset))
    }

    pub(crate) fn lookup(&self, span: Span) -> Option<(&ModuleSource, Span)> {
        self.import_at(span)
            .map(|(offset, source)| (source, span.unshifted(offset)))
    }

    pub(crate) fn locate(&self, mut diagnostic: Diagnostic) -> Diagnostic {
        self.locate_span(&mut diagnostic.span, &mut diagnostic.source);
        for frame in &mut diagnostic.stack_frames {
            self.locate_span(&mut frame.span, &mut frame.source);
        }
        diagnostic
    }

    fn locate_span(&self, span: &mut Span, location: &mut Option<SourceLocation>) {
        if location.is_some() {
            return;
        }
        let Some((offset, source)) = self.import_at(*span) else {
            return;
        };
        *span = span.unshifted(offset);
        *location = Some(SourceLocation::at(&source.name, &source.text, span.start));
    }

    fn import_at(&self, span: Span) -> Option<(usize, &ModuleSource)> {
        let index = self
            .imports
            .partition_point(|(offset, _)| *offset <= span.start);
        let (offset, source) = self.imports.get(index.checked_sub(1)?)?;
        (span.start <= span.end && span.end <= offset + source.text.len())
            .then_some((*offset, source))
    }
}
