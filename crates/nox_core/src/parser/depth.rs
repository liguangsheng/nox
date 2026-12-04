use super::{statement_span, MAX_AST_DEPTH};
use crate::{ArrayElement, Diagnostic, Expr, ExprKind, MapEntry, Span, Stmt};

#[inline(never)]
pub(super) fn check_expr(expr: Expr) -> Result<Expr, Diagnostic> {
    if expr_fits(&expr, MAX_AST_DEPTH) {
        Ok(expr)
    } else {
        Err(too_deep(expr.span))
    }
}

#[inline(never)]
pub(super) fn check_stmt(stmt: Stmt) -> Result<Stmt, Diagnostic> {
    if stmt_fits(&stmt, MAX_AST_DEPTH) {
        Ok(stmt)
    } else {
        Err(too_deep(statement_span(&stmt)))
    }
}

#[cold]
fn too_deep(span: Span) -> Diagnostic {
    Diagnostic::new("syntax tree nesting is too deep", span).with_code("parse.nesting-depth")
}

fn expr_fits(expr: &Expr, depth: usize) -> bool {
    let Some(child_depth) = depth.checked_sub(1) else {
        return false;
    };
    let child = |expr: &Expr| expr_fits(expr, child_depth);
    match &expr.kind {
        ExprKind::Literal(_) | ExprKind::Variable(_) => true,
        ExprKind::StringInterpolation(parts) => parts
            .iter()
            .filter_map(|part| part.expression.as_ref())
            .all(child),
        ExprKind::Question { value }
        | ExprKind::Await { value }
        | ExprKind::Assign { value, .. }
        | ExprKind::Unary { right: value, .. }
        | ExprKind::Field {
            receiver: value, ..
        } => child(value),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            array: left,
            index: right,
        } => child(left) && child(right),
        ExprKind::IndexAssign {
            container,
            index,
            value,
        } => child(container) && child(index) && child(value),
        ExprKind::Call { callee, args, .. } => child(callee) && args.iter().all(child),
        ExprKind::ArrayLiteral { elements } => elements.iter().all(|element| match element {
            ArrayElement::Expr(expr) | ArrayElement::Spread(expr) => child(expr),
        }),
        ExprKind::TupleLiteral { elements } => elements.iter().all(child),
        ExprKind::MapLiteral { entries } => entries.iter().all(|entry| match entry {
            MapEntry::Entry { key, value } => child(key) && child(value),
            MapEntry::Spread(expr) => child(expr),
        }),
        ExprKind::RecordLiteral { fields, .. } => fields.iter().all(|(_, expr, _)| child(expr)),
        ExprKind::FunctionLiteral { body, .. } => block_fits(body, child_depth),
    }
}

fn stmt_fits(stmt: &Stmt, depth: usize) -> bool {
    let Some(child_depth) = depth.checked_sub(1) else {
        return false;
    };
    let child = |expr: &Expr| expr_fits(expr, child_depth);
    let block = |body: &[Stmt]| block_fits(body, child_depth);
    match stmt {
        Stmt::Let { initializer, .. }
        | Stmt::Return {
            value: initializer, ..
        }
        | Stmt::Expression {
            expression: initializer,
            ..
        } => child(initializer),
        Stmt::If {
            condition,
            then_branch,
            else_branch,
            ..
        }
        | Stmt::IfLet {
            value: condition,
            then_branch,
            else_branch,
            ..
        } => child(condition) && block(then_branch) && block(else_branch),
        Stmt::While {
            condition, body, ..
        }
        | Stmt::WhileLet {
            value: condition,
            body,
            ..
        }
        | Stmt::LetElse {
            value: condition,
            else_branch: body,
            ..
        } => child(condition) && block(body),
        Stmt::For {
            start, end, body, ..
        } => child(start) && child(end) && block(body),
        Stmt::Match {
            value,
            cases,
            default,
            ..
        } => {
            child(value)
                && cases.iter().all(|case| block(&case.body))
                && default.as_deref().is_none_or(block)
        }
        Stmt::Function { body, .. }
        | Stmt::Block {
            statements: body, ..
        } => block(body),
        Stmt::Impl { methods, .. } => methods.iter().all(|method| block(&method.body)),
        Stmt::Import { .. }
        | Stmt::TypeAlias { .. }
        | Stmt::Enum { .. }
        | Stmt::Trait { .. }
        | Stmt::Record { .. }
        | Stmt::Break { .. }
        | Stmt::Continue { .. } => true,
    }
}

fn block_fits(statements: &[Stmt], depth: usize) -> bool {
    statements.iter().all(|stmt| stmt_fits(stmt, depth))
}
