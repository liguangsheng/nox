use super::*;

#[test]
fn formatter_keeps_literal_placeholders_and_carriage_returns() {
    let mut engine = Engine::new();
    for source in [
        r#"let value: int = 42; r"${value}";"#,
        r#"let value: int = 42; "\${value}";"#,
        "\"\"\"first\r\nsecond\"\"\";",
    ] {
        let original = engine.eval(source).unwrap();
        let formatted = engine.format_source(source).unwrap();
        assert_eq!(engine.eval(&formatted).unwrap(), original);
        assert_eq!(engine.format_source(&formatted).unwrap(), formatted);
    }
}

#[test]
fn formatter_preserves_comments_and_layout() {
    let engine = Engine::new();
    let cases = [
        (
            "/// Adds one.\nfn add(n:int)->int{\n// before\nreturn n+1; // after\n// inside\n}\n// eof",
            "/// Adds one.\nfn add(n: int) -> int {\n    // before\n    return n + 1; // after\n    // inside\n}\n// eof\n",
        ),
        (
            "record User{ name:str // field\n}\n\n/// Usage.\nlet url:str=r\"https://nox\";",
            "record User {\n    name: str, // field\n}\n\n/// Usage.\nlet url: str = \"https://nox\";\n",
        ),
        (
            "let values:[int]=[1, // first\n2,\n// third\n3];",
            "let values: [int] = [1, // first\n    2,\n    // third\n    3];\n",
        ),
        (" \t// only\r\n\r\n/// comment", "// only\n\n/// comment\n"),
        ("let s:str=\"${1 // detail}\";", "let s:str=\"${1 // detail}\";"),
        ("let a:int=(// grouped\n1);", "let a:int=(// grouped\n1);"),
    ];
    for (source, expected) in cases {
        let formatted = engine.format_source(source).unwrap();
        assert_eq!(formatted, expected);
        assert_eq!(engine.format_source(&formatted).unwrap(), formatted);
    }
}

#[test]
fn lexes_keywords_literals_and_spans() {
    let tokens =
        lex("export record User { name: str, } let answer: int = 42; answer.name; true && false || true; for i in 0..3 {} match (answer) { 42 => {} _ => {} } [1]?").unwrap();
    assert_eq!(tokens[0].kind, TokenKind::Export);
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Record));
    assert!(tokens
        .iter()
        .any(|token| token.kind == TokenKind::Identifier("answer".to_string())));
    assert!(tokens.iter().any(|token| {
        token.kind == TokenKind::Identifier("User".to_string())
            && token.span == Span { start: 14, end: 18 }
    }));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Dot));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Let));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Colon));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Int(42)));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::AndAnd));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::OrOr));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::For));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::In));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Match));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::FatArrow));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::DotDot));
    assert!(tokens.iter().any(|token| token.kind == TokenKind::Question));
    assert!(tokens
        .iter()
        .any(|token| token.kind == TokenKind::LeftBracket));
    assert!(tokens
        .iter()
        .any(|token| token.kind == TokenKind::RightBracket));
}

#[test]
fn lexes_string_escape_sequences() {
    let tokens = lex(r#""line\n\t\"quote\"\\";"#).unwrap();
    assert_eq!(
        tokens[0].kind,
        TokenKind::String("line\n\t\"quote\"\\".to_string())
    );
}

#[test]
fn lexes_interpolated_string_parts_and_escaped_dollar() {
    let tokens = lex(r#""name=${name}, price=\${price}, count=${count + 1}";"#).unwrap();
    let TokenKind::InterpolatedString(parts) = &tokens[0].kind else {
        panic!("expected interpolated string token");
    };
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[0].text, "name=");
    assert_eq!(parts[1].expression.as_deref(), Some("name"));
    assert_eq!(parts[2].text, ", price=${price}, count=");
    assert_eq!(parts[3].expression.as_deref(), Some("count + 1"));
}

#[test]
fn lexes_nested_interpolation_string_escape_at_utf8_boundary() {
    let tokens = lex("\"outer ${\"inner \\ى\"}\";").unwrap();
    let TokenKind::InterpolatedString(parts) = &tokens[0].kind else {
        panic!("expected interpolated string token");
    };
    assert_eq!(parts[1].expression.as_deref(), Some("\"inner \\ى\""));
}

#[test]
fn parser_rejects_deep_unary_expression_without_panicking() {
    let source = format!("{}1;", "~".repeat(200));
    let tokens = lex(&source).unwrap();
    let err = parse(tokens).unwrap_err();

    assert_eq!(err.code, "parse.nesting-depth");
}

#[test]
fn lexer_string_extended_handles_multiline_and_raw_strings() {
    let tokens = lex("\"\"\"line one\nline two\"\"\" r\"raw\\n${name}\"").unwrap();
    assert_eq!(
        tokens[0].kind,
        TokenKind::String("line one\nline two".to_string())
    );
    assert_eq!(
        tokens[1].kind,
        TokenKind::String(r"raw\n${name}".to_string())
    );
}

#[test]
fn lexer_string_extended_rejects_unterminated_extended_strings() {
    let err = lex("\"\"\"open").unwrap_err();
    assert!(err.message.contains("unterminated multiline string"));

    let err = lex("r\"open").unwrap_err();
    assert!(err.message.contains("unterminated raw string"));
}

#[test]
fn lexer_character_literals_lower_to_strings() {
    let tokens = lex(r#"'A' '界' '\n' '\'' '\\'"#).unwrap();
    assert_eq!(tokens[0].kind, TokenKind::String("A".to_string()));
    assert_eq!(tokens[1].kind, TokenKind::String("界".to_string()));
    assert_eq!(tokens[2].kind, TokenKind::String("\n".to_string()));
    assert_eq!(tokens[3].kind, TokenKind::String("'".to_string()));
    assert_eq!(tokens[4].kind, TokenKind::String("\\".to_string()));
}

#[test]
fn lexer_character_literals_reject_invalid_shapes() {
    for source in ["''", "'ab'", "'\\r'", "'open", "'\n'"] {
        let err = lex(source).unwrap_err();
        assert_eq!(err.code, "lex.invalid-character");
    }
}

#[test]
fn lexer_integer_literal_radices_and_separators() {
    let tokens = lex("0xff 0b1010 0o17 1_000_000").unwrap();
    assert_eq!(tokens[0].kind, TokenKind::Int(255));
    assert_eq!(tokens[1].kind, TokenKind::Int(10));
    assert_eq!(tokens[2].kind, TokenKind::Int(15));
    assert_eq!(tokens[3].kind, TokenKind::Int(1_000_000));
}

#[test]
fn lexer_integer_literal_rejects_malformed_inputs() {
    for source in ["0x", "0b102", "0o18", "1__0", "1_"] {
        let err = lex(source).unwrap_err();
        assert_eq!(err.code, "lex.invalid-integer");
    }
}

#[test]
fn rejects_unsupported_string_escape() {
    let err = lex(r#""bad \r";"#).unwrap_err();
    assert!(err.message.contains("unsupported escape sequence '\\r'"));
}

#[test]
fn rejects_invalid_string_interpolation_placeholder() {
    let err = lex(r#""bad ${}";"#).unwrap_err();
    assert_eq!(err.code, "string.interpolation");
    assert!(err
        .message
        .contains("string interpolation placeholder cannot be empty"));

    let err = lex(r#""bad ${name"#).unwrap_err();
    assert_eq!(err.code, "string.interpolation");
    assert!(err
        .message
        .contains("unterminated string interpolation placeholder"));
}

#[test]
fn rejects_multiline_string_literal() {
    let err = lex("\"bad\nstring\";").unwrap_err();
    assert!(err.message.contains("multiline strings are not supported"));
}

#[test]
fn compiles_ast_to_bytecode_module() {
    let tokens = lex(r#"
            let value: int = 1;
            fn id(input: int) -> int {
                return input;
            }
            id(value);
            "#)
    .unwrap();
    let module = parse(tokens).unwrap();
    let bytecode = compile(&module);
    assert!(bytecode
        .instructions
        .iter()
        .any(|instruction| matches!(instruction, bytecode::Instruction::Define { .. })));
    assert!(bytecode
        .instructions
        .iter()
        .any(|instruction| matches!(instruction, bytecode::Instruction::Call { .. })));
    assert!(bytecode
        .instructions
        .iter()
        .any(|instruction| matches!(instruction, bytecode::Instruction::Function { .. })));
}

#[test]
fn parses_option_and_result_type_syntax() {
    let tokens = lex(r#"
        fn read(input: option[int]) -> result[str, str] {
            return "unused";
        }
        "#)
    .unwrap();
    let module = parse(tokens).unwrap();
    let Stmt::Function {
        params,
        return_type,
        ..
    } = &module.statements[0]
    else {
        panic!("expected function declaration");
    };
    assert_eq!(params[0].ty, Type::Option(Box::new(Type::Int)));
    assert_eq!(
        *return_type,
        Type::Result {
            ok: Box::new(Type::Str),
            err: Box::new(Type::Str),
        }
    );
    assert_eq!(params[0].ty.to_string(), "option[int]");
    assert_eq!(return_type.to_string(), "result[str, str]");
}

#[test]
fn parser_ast_golden_for_trait_impl_and_async_function() {
    let tokens = lex(r#"
        export trait Display {
            fn to_str(self: Self) -> str;
        }

        record User {
            name: str,
        }

        impl Display for User {
            fn to_str(self: User) -> str {
                return self.name;
            }
        }

        export async fn load<T: Stringify>(value: T) -> result[str, str] {
            return ok("ready");
        }
        "#)
    .unwrap();
    let module = parse(tokens).unwrap();

    let Stmt::Trait {
        name,
        methods,
        exported,
        ..
    } = &module.statements[0]
    else {
        panic!("expected trait declaration");
    };
    assert_eq!(name, "Display");
    assert!(*exported);
    assert_eq!(methods.len(), 1);
    assert_eq!(methods[0].name, "to_str");
    assert_eq!(methods[0].params[0].name, "self");
    assert_eq!(methods[0].params[0].ty, Type::Generic("Self".to_string()));
    assert_eq!(methods[0].return_type, Type::Str);

    let Stmt::Impl {
        trait_name,
        target,
        methods,
        ..
    } = &module.statements[2]
    else {
        panic!("expected impl declaration");
    };
    assert_eq!(trait_name, "Display");
    assert_eq!(*target, Type::Record("User".to_string()));
    assert_eq!(methods.len(), 1);
    assert_eq!(methods[0].name, "to_str");
    assert_eq!(methods[0].params[0].ty, Type::Record("User".to_string()));
    assert_eq!(methods[0].return_type, Type::Str);

    let Stmt::Function {
        name,
        is_async,
        type_params,
        type_param_constraints,
        type_param_trait_bounds,
        params,
        return_type,
        exported,
        ..
    } = &module.statements[3]
    else {
        panic!("expected async function declaration");
    };
    assert_eq!(name, "load");
    assert!(*is_async);
    assert!(*exported);
    assert_eq!(type_params, &vec!["T".to_string()]);
    assert_eq!(
        type_param_constraints,
        &vec![vec![ConstraintMarker::Stringify]]
    );
    assert_eq!(type_param_trait_bounds, &vec![Vec::<String>::new()]);
    assert_eq!(params[0].ty, Type::Generic("T".to_string()));
    assert_eq!(
        *return_type,
        Type::Result {
            ok: Box::new(Type::Str),
            err: Box::new(Type::Str),
        }
    );
}

#[test]
fn rejects_invalid_option_and_result_type_arity() {
    for (source, message) in [
        ("let value: option[] = null;", "expected type name"),
        (
            "let value: option[int, str] = null;",
            "expected ']' after option type",
        ),
        (
            "let value: result[int] = null;",
            "expected ',' after result ok type",
        ),
        (
            "let value: result[int, str, bool] = null;",
            "expected ']' after result type",
        ),
    ] {
        let tokens = lex(source).unwrap();
        let diagnostics = parse_all(tokens).unwrap_err();
        assert!(
            diagnostics[0].message.contains(message),
            "expected {message:?}, got {:?}",
            diagnostics[0].message
        );
    }
}

#[test]
fn bytecode_verifier_rejects_invalid_jump_target() {
    let module = BytecodeModule {
        instructions: vec![bytecode::Instruction::Jump {
            target: 2,
            span: Span { start: 0, end: 0 },
        }],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "invalid jump target");
}

#[test]
fn bytecode_verifier_rejects_stack_underflow() {
    let module = BytecodeModule {
        instructions: vec![bytecode::Instruction::Pop {
            span: Span { start: 0, end: 0 },
        }],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "stack underflow");
}

#[test]
fn bytecode_verifier_rejects_map_stack_underflow() {
    let module = BytecodeModule {
        instructions: vec![bytecode::Instruction::Map {
            value_type: Type::Int,
            entries: vec![bytecode::MapInstructionEntry::Entry],
            span: Span { start: 0, end: 0 },
        }],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "stack underflow");
}

#[test]
fn bytecode_verifier_rejects_record_stack_underflow() {
    let module = BytecodeModule {
        instructions: vec![bytecode::Instruction::Record {
            name: "User".to_string(),
            fields: vec!["name".to_string()],
            span: Span { start: 0, end: 0 },
        }],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "stack underflow");
}

#[test]
fn bytecode_verifier_rejects_field_stack_underflow() {
    let module = BytecodeModule {
        instructions: vec![bytecode::Instruction::Field {
            name: "name".to_string(),
            span: Span { start: 0, end: 0 },
        }],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "stack underflow");
}

#[test]
fn bytecode_verifier_rejects_scope_underflow() {
    let module = BytecodeModule {
        instructions: vec![bytecode::Instruction::EndScope {
            span: Span { start: 0, end: 0 },
        }],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "scope stack underflow");
}

#[test]
fn bytecode_verifier_rejects_branch_exit_scope_underflow() {
    let module = BytecodeModule {
        instructions: vec![bytecode::Instruction::BranchExit {
            exits: 1,
            target: 1,
            span: Span { start: 0, end: 0 },
        }],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "branch exit pops more scopes than are open");
}

#[test]
fn bytecode_verifier_rejects_malformed_nested_function_body() {
    let module = BytecodeModule {
        instructions: vec![bytecode::Instruction::Function {
            name: "bad".to_string(),
            is_async: false,
            type_params: Vec::new(),
            params: Vec::new(),
            return_type: Type::Null,
            body: BytecodeModule {
                instructions: vec![bytecode::Instruction::Return {
                    span: Span { start: 0, end: 0 },
                }],
            },
            span: Span { start: 0, end: 0 },
        }],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "stack underflow");
}

#[test]
fn bytecode_verifier_rejects_stack_mismatch_at_branch_join() {
    let span = Span { start: 0, end: 0 };
    let module = BytecodeModule {
        instructions: vec![
            bytecode::Instruction::Constant {
                value: Value::Bool(true),
                span,
            },
            bytecode::Instruction::JumpIfFalse { target: 3, span },
            bytecode::Instruction::Constant {
                value: Value::Int(1),
                span,
            },
            bytecode::Instruction::Pop { span },
        ],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "stack height mismatch");
}

#[test]
fn bytecode_verifier_rejects_scope_mismatch_at_branch_join() {
    let span = Span { start: 0, end: 0 };
    let module = BytecodeModule {
        instructions: vec![
            bytecode::Instruction::Constant {
                value: Value::Bool(true),
                span,
            },
            bytecode::Instruction::JumpIfFalse { target: 3, span },
            bytecode::Instruction::BeginScope { span },
            bytecode::Instruction::EndScope { span },
        ],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "scope depth mismatch");
}

#[test]
fn bytecode_verifier_rejects_incompatible_branches_to_same_target() {
    let span = Span { start: 0, end: 0 };
    let module = BytecodeModule {
        instructions: vec![
            bytecode::Instruction::Constant {
                value: Value::Bool(true),
                span,
            },
            bytecode::Instruction::JumpIfFalse { target: 5, span },
            bytecode::Instruction::Constant {
                value: Value::Int(0),
                span,
            },
            bytecode::Instruction::Constant {
                value: Value::Int(0),
                span,
            },
            bytecode::Instruction::Jump { target: 5, span },
            bytecode::Instruction::Pop { span },
        ],
    };
    let err = bytecode::verify(&module).unwrap_err();
    assert_bytecode_verifier_error(&err, "incompatible branches");
}

fn assert_bytecode_verifier_error(err: &crate::Diagnostic, message: &str) {
    assert_eq!(err.code, "bytecode.verifier");
    assert!(
        err.message.contains(message),
        "expected {message:?}, got {:?}",
        err.message
    );
}

#[test]
fn checks_and_inspects_bytecode_without_running() {
    let mut engine = Engine::new();
    engine.check("let value: int = 42; value;").unwrap();

    let bytecode = engine
        .inspect_bytecode("let value: int = 42; value;")
        .unwrap();
    assert!(bytecode.contains("Define"));
    assert!(bytecode.contains("Pop"));
}

#[test]
fn rejects_untyped_variable_declaration() {
    let tokens = lex("let answer = 42;").unwrap();
    let err = parse(tokens).unwrap_err();
    assert_eq!(err.code, "parse.expected-token");
    assert!(err.message.contains("expected ':'"));
}

#[test]
fn parser_collects_multiple_top_level_errors() {
    let tokens = lex(r#"
            let first = 1;
            let second = 2;
            "#)
    .unwrap();
    let diagnostics = parse_all(tokens).unwrap_err();
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].code, "parse.expected-token");
    assert_eq!(diagnostics[1].code, "parse.expected-token");
    assert!(diagnostics[0].message.contains("expected ':'"));
    assert!(diagnostics[1].message.contains("expected ':'"));
}

#[test]
fn parser_recovers_after_invalid_for_statement() {
    let tokens = lex(r#"
            for i in 0..3;
            let later = 1;
            "#)
    .unwrap();
    let diagnostics = parse_all(tokens).unwrap_err();
    assert_eq!(diagnostics.len(), 2);
    assert!(diagnostics[0].message.contains("expected '{'"));
    assert!(diagnostics[1].message.contains("expected ':'"));
}

#[test]
fn parser_handles_large_repeated_malformed_declarations_without_panicking() {
    let mut source = String::new();
    for index in 0..256 {
        source.push_str(&format!("let item_{index} = {index};\n"));
    }

    let tokens = lex(&source).unwrap();
    let diagnostics = parse_all(tokens).unwrap_err();

    assert_eq!(diagnostics.len(), 256);
    assert!(diagnostics
        .iter()
        .all(|diagnostic| diagnostic.code == "parse.expected-token"));
}

#[test]
fn type_checker_handles_large_independent_mismatches_without_panicking() {
    let mut source = String::new();
    for index in 0..128 {
        source.push_str(&format!("let item_{index}: int = \"bad-{index}\";\n"));
    }

    let mut engine = Engine::new();
    let diagnostics = engine.check_diagnostics(&source).unwrap_err();

    assert_eq!(diagnostics.len(), 128);
    assert!(diagnostics
        .iter()
        .all(|diagnostic| diagnostic.code == "type.mismatch"));
}

#[test]
fn parser_rejects_deep_await_type_pattern_assignment_and_else_if_chains() {
    for source in [
        format!(
            "async fn f() -> int {{ return {}1; }}",
            "await ".repeat(200)
        ),
        format!("let x: {}int{} = [];", "[".repeat(200), "]".repeat(200)),
        format!(
            "let {}x{} = none else {{}};",
            "some(".repeat(200),
            ")".repeat(200)
        ),
        format!("{}1;", "a = ".repeat(200)),
        format!(
            "if (true) {{}} {} else {{}}",
            " else if (false) {}".repeat(200)
        ),
    ] {
        let tokens = lex(&source).unwrap();
        let err = parse(tokens).unwrap_err();
        assert_eq!(err.code, "parse.nesting-depth", "{source}");
    }
}

#[test]
fn binary_precedence_and_left_associativity_survive_formatting() {
    let mut engine = Engine::new();
    for (source, expected) in [
        ("20-5-2*3;", Value::Int(9)),
        ("1<<2+1;", Value::Int(8)),
        ("8|1^3&2;", Value::Int(11)),
        ("false&&true||2+2<=4==true;", Value::Bool(true)),
    ] {
        assert_eq!(engine.eval(source).unwrap(), expected, "{source}");
        let formatted = engine.format_source(source).unwrap();
        assert_eq!(engine.eval(&formatted).unwrap(), expected, "{formatted}");
    }
}

#[test]
fn engine_entrypoints_bound_ast_depth() {
    let mut engine = Engine::new();
    let limit = parser::MAX_AST_DEPTH;
    let supported = format!("1{};", " + 1".repeat(limit - 2));
    let too_deep = format!("({}) * 2;", supported.trim_end_matches(';'));

    engine.check(&supported).unwrap();
    assert_eq!(
        engine.eval(&supported).unwrap(),
        Value::Int(limit as i64 - 1)
    );
    assert_eq!(engine.format_source(&supported).unwrap().trim(), supported);

    assert_eq!(
        engine.check(&too_deep).unwrap_err().code,
        "parse.nesting-depth"
    );
    assert_eq!(
        engine.eval(&too_deep).unwrap_err().code,
        "parse.nesting-depth"
    );
    assert_eq!(
        engine.format_source(&too_deep).unwrap_err().code,
        "parse.nesting-depth"
    );
    let diagnostics = engine.check_diagnostics(&too_deep).unwrap_err();
    assert_eq!(diagnostics[0].code, "parse.nesting-depth");
    assert_eq!(engine.eval("20 + 22;").unwrap(), Value::Int(42));
}

#[test]
fn formatter_preserves_index_assign_container_precedence() {
    let mut engine = Engine::new();
    let assign_source = r#"
let a: [int] = [1];
let b: [int] = [2];
(a = b)[0] = 9;
a[0];
"#;
    let before = engine.eval(assign_source).unwrap();
    let formatted = engine.format_source(assign_source).unwrap();
    assert!(formatted.contains("(a = b)[0] = 9;"), "{formatted}");
    assert_eq!(engine.format_source(&formatted).unwrap(), formatted);
    engine.check(&formatted).unwrap();
    assert_eq!(engine.eval(&formatted).unwrap(), before);

    let await_source = r#"
async fn rows() -> [int] {
    return [21, 22];
}
async fn update() -> int {
    (await rows())[0] = 9;
    return 1;
}
await update();
"#;
    let formatted_await = engine.format_source(await_source).unwrap();
    assert!(
        formatted_await.contains("(await rows())[0] = 9;"),
        "{formatted_await}"
    );
    assert_eq!(
        engine.format_source(&formatted_await).unwrap(),
        formatted_await
    );
}
