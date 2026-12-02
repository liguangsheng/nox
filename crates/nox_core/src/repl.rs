use std::{
    cell::RefCell,
    collections::HashSet,
    rc::{Rc, Weak},
};

use crate::{
    bytecode::verify, match_pattern_binding_names, reject_top_level_task, stmt_span,
    top_level_declaration_name, vm::Captures, Compiler, Control, Diagnostic, Engine, Env, GcHeap,
    ModuleSource, SourceMap, Span, Stmt, TypeChecker, Value,
};

/// Interactive bindings and bytecode metadata, independent of one-shot Engine evaluations.
pub struct Repl {
    // The private heap allocation identifies the engine even if it moves.
    engine_heap: Weak<RefCell<GcHeap>>,
    env: Env,
    checker: TypeChecker,
    compiler: Compiler,
    declared: HashSet<String>,
    captures: Rc<RefCell<Captures>>,
    sources: SourceMap,
}

impl Repl {
    pub fn new(engine: &Engine) -> Self {
        Self {
            engine_heap: Rc::downgrade(&engine.heap),
            env: engine.root_env(),
            checker: TypeChecker::new_with_hosts(&engine.host_functions),
            compiler: Compiler::default(),
            declared: HashSet::new(),
            captures: Rc::default(),
            sources: SourceMap::new(""),
        }
    }

    /// Run only the supplied input with the engine that created this REPL.
    /// A different engine is rejected before parsing. On execution error,
    /// top-level bindings are restored, but shared mutations and host effects are not.
    pub fn eval(&mut self, engine: &Engine, source: &str) -> Result<Value, Diagnostic> {
        if !std::ptr::eq(self.engine_heap.as_ptr(), Rc::as_ptr(&engine.heap)) {
            return Err(Diagnostic::new(
                "REPL input requires the Engine that created this session",
                Span { start: 0, end: 0 },
            )
            .with_code("repl.engine-mismatch"));
        }
        self.eval_inner(engine, source)
            .map_err(|err| self.sources.locate(err))
    }

    fn eval_inner(&mut self, engine: &Engine, source: &str) -> Result<Value, Diagnostic> {
        let module = self
            .sources
            .parse_import(ModuleSource::new("<repl>", source))?;
        let mut declared = HashSet::new();
        for stmt in &module.statements {
            let names: Vec<String> = match stmt {
                Stmt::Let { target, .. } => target.names().into_iter().map(str::to_owned).collect(),
                Stmt::LetElse { pattern, .. } => match_pattern_binding_names(pattern),
                _ => top_level_declaration_name(stmt)
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
            };
            for name in names {
                if self.declared.contains(&name) || declared.contains(&name) {
                    return Err(Diagnostic::new(
                        format!("name '{name}' redeclared"),
                        stmt_span(stmt),
                    )
                    .with_code("module.name-conflict"));
                }
                declared.insert(name);
            }
        }
        let mut checker = self.checker.clone();
        checker.check_increment(&module)?;
        let mut compiler = self.compiler.clone();
        let bytecode = compiler.compile_increment(&module);
        verify(&bytecode)?;

        let previous = self.env.snapshot();
        let mut vm = engine.create_vm(self.env.clone(), &self.sources);
        vm.set_captures(self.captures.clone());
        match vm.execute(&bytecode).and_then(|control| match control {
            Control::Value(value) | Control::Return(value) => reject_top_level_task(value),
        }) {
            Ok(value) => {
                self.checker = checker;
                self.compiler = compiler;
                self.declared.extend(declared);
                Ok(value)
            }
            Err(err) => {
                self.env.restore(previous);
                Err(err)
            }
        }
    }
}
