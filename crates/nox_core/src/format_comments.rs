use crate::{lex, lexer::lex_with_comments, Span, Token, TokenKind};

pub(crate) fn has_interpolation_comments(tokens: &[Token]) -> bool {
    tokens.iter().any(|token| match &token.kind {
        TokenKind::InterpolatedString(parts) => parts
            .iter()
            .filter_map(|part| part.expression.as_deref())
            .filter(|source| source.contains("//"))
            .any(|source| {
                lex_with_comments(source).is_ok_and(|(tokens, comments)| {
                    !comments.is_empty() || has_interpolation_comments(&tokens)
                })
            }),
        _ => false,
    })
}

pub(crate) fn restore(
    source: &str,
    original: &[Token],
    comments: &[Span],
    formatted: &str,
) -> Option<String> {
    let canonical = lex(formatted).ok()?;
    let anchors = align(original, &canonical)?;
    let mut output = String::with_capacity(source.len().max(formatted.len()));
    let mut cursor = 0;
    let mut line_start = 0;
    let mut token = 0;
    let mut pending = comments;

    while let Some(first) = pending.first() {
        while original[token].span.end <= first.start && original[token].kind != TokenKind::Eof {
            token += 1;
        }
        let next = &original[token];
        let count = pending.partition_point(|comment| comment.end <= next.span.start);
        let (group, rest) = pending.split_at(count);
        pending = rest;

        let previous = token.checked_sub(1);
        let start = match previous {
            Some(index) => anchors[index]?.end,
            None => 0,
        };
        let end = anchors[token]?.start;
        let mut start = start;
        if formatted[start..end].starts_with(',') {
            start += 1;
        }
        let whitespace = &formatted[start..end];
        if !whitespace.trim().is_empty() {
            return None;
        }

        let code = &formatted[cursor..start];
        if let Some(last_break) = code.rfind('\n') {
            line_start = cursor + last_break + 1;
        }
        let inline = previous
            .is_some_and(|index| !source[original[index].span.end..first.start].contains('\n'));
        let has_next = next.kind != TokenKind::Eof;
        let split = whitespace.rsplit_once('\n');
        let indent = match split {
            Some((_, indent)) => {
                line_start = end - indent.len();
                indent.to_string()
            }
            None if previous.is_some() && has_next => " ".repeat(
                formatted[line_start..start]
                    .bytes()
                    .take_while(|byte| *byte == b' ')
                    .count()
                    + 4,
            ),
            None => String::new(),
        };

        output.push_str(code);
        if inline {
            output.push(' ');
        } else if previous.is_some() {
            output.push_str(split.map_or("", |(breaks, _)| breaks));
            output.push('\n');
        }

        for (index, comment) in group.iter().enumerate() {
            if index > 0 {
                let previous_comment = group[index - 1];
                for _ in source[previous_comment.end..comment.start]
                    .bytes()
                    .filter(|b| *b == b'\n')
                {
                    output.push('\n');
                }
            }
            if (index > 0 || !inline) && has_next {
                output.push_str(&indent);
                if next.kind == TokenKind::RightBrace && split.is_some() {
                    output.push_str("    ");
                }
            }
            output.push_str(source[comment.start..comment.end].trim_end_matches('\r'));
        }
        output.push('\n');
        if inline && group.len() == 1 {
            if let Some((breaks, _)) = split {
                output.push_str(breaks);
            }
        }
        if has_next {
            output.push_str(&indent);
        }
        cursor = end;
    }

    output.push_str(&formatted[cursor..]);
    Some(output)
}

// The printer may add trailing commas or normalize parentheses. If an anchor
// is lost, keep the original instead of moving a comment to another token.
fn align(original: &[Token], canonical: &[Token]) -> Option<Vec<Option<Span>>> {
    let mut anchors = Vec::with_capacity(original.len());
    let mut canonical = canonical.iter().peekable();
    for token in original {
        loop {
            let next = canonical.peek()?;
            if token.kind == next.kind
                || matches!(
                    (&token.kind, &next.kind),
                    (
                        TokenKind::InterpolatedString(_),
                        TokenKind::InterpolatedString(_)
                    )
                )
            {
                anchors.push(Some(next.span));
                canonical.next();
                break;
            }
            if layout_token(&next.kind) {
                canonical.next();
            } else if layout_token(&token.kind) {
                anchors.push(None);
                break;
            } else {
                return None;
            }
        }
    }
    Some(anchors)
}

fn layout_token(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::LeftParen | TokenKind::RightParen | TokenKind::Comma
    )
}
