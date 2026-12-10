//! Shader code: what reads, what is refused and why.

use crate::{MAX_SHADER_OPS, Shader, ShaderOp, ShaderParam, ShaderPattern, ShaderProgram};

fn param(name: &str, value: f64) -> ShaderParam {
    ShaderParam { name: name.into(), value }
}

fn error(source: &str) -> String {
    ShaderProgram::compile(source, &[param("speed", 2.0)]).err().map(|e| e.message).unwrap_or_default()
}

#[test]
fn lets_params_inputs_and_comments_read() {
    let p = ShaderProgram::compile("// rings\nlet r = length(x, y);\n0.5 + 0.5 * sin(tau * (r - speed * time)) // drift\n", &[param("speed", 2.0)])
        .unwrap();
    assert_eq!(p.lets(), 1);
    // The parameter's value is read in, and `pointer.x` is one name.
    assert!(p.ops().contains(&ShaderOp::Const(2.0)));
    assert!(ShaderProgram::compile("x - pointer.x + y % 2 - -pointer.y", &[]).is_ok());
}

#[test]
fn syntax_errors_say_what_and_where() {
    let e = ShaderProgram::compile("sin(x", &[]).unwrap_err();
    assert!(e.message.contains(')'), "{e:?}");
    assert_eq!(e.at, 5);
    for (source, says) in [
        ("", "Type"),
        ("let a = x;", "value to draw"),
        ("let a = x 1", "`;`"),
        ("foo + 1", "`foo`"),
        ("bar(x)", "function"),
        ("sin(x, y)", "takes 1"),
        ("sin", "brackets"),
        ("x y", "operator"),
        ("x)", "no ("),
        ("let x = 1; x", "already"),
        ("1 $ 2", "$"),
    ] {
        assert!(error(source).contains(says), "{source:?}: {:?}", error(source));
    }
}

#[test]
fn a_source_past_the_budget_is_refused_with_a_reason() {
    let fits = vec!["x"; MAX_SHADER_OPS / 2].join(" + ");
    assert!(ShaderProgram::compile(&fits, &[]).is_ok());
    let past = vec!["x"; MAX_SHADER_OPS].join(" + ");
    assert!(ShaderProgram::compile(&past, &[]).unwrap_err().message.contains("steps for every pixel"));
    // Deep nesting is refused too, without overflowing the parser's own stack.
    let deep = format!("{}x{}", "(1 + ".repeat(5_000), ")".repeat(5_000));
    assert!(ShaderProgram::compile(&deep, &[]).is_err());
}

#[test]
fn bad_parameter_names_are_refused() {
    for ps in [vec![param("time", 1.0)], vec![param("a b", 1.0)], vec![param("k", 1.0), param("k", 2.0)]] {
        assert!(ShaderProgram::compile("x", &ps).is_err(), "{ps:?}");
    }
    // As many as the limit read, the last too; one more is refused, not dropped.
    let mut ps: Vec<ShaderParam> = (0..crate::MAX_SHADER_PARAMS).map(|k| param(&format!("p{k}"), 1.0)).collect();
    let last = format!("p{}", crate::MAX_SHADER_PARAMS - 1);
    assert!(ShaderProgram::compile(&last, &ps).is_ok());
    ps.push(param("extra", 1.0));
    assert!(ShaderProgram::compile("x", &ps).unwrap_err().message.contains("parameters"));
    // And the shader carrying them doesn't show, though it is visible.
    let s = Shader { pattern: ShaderPattern::Code, source: "x".into(), params: ps, ..Shader::default() };
    assert!(!crate::Effect { kind: crate::EffectKind::Shader(s), visible: true }.shows());
}

#[test]
fn only_a_code_shader_has_code_and_old_files_read_unchanged() {
    assert!(Shader::default().code().is_none());
    let s = Shader { pattern: ShaderPattern::Code, source: "x +".into(), ..Shader::default() };
    assert!(matches!(s.code(), Some(Err(_))));
    // A built-in shader writes no source or parameters, and reads back the same.
    let json = serde_json::to_string(&Shader::default()).unwrap();
    assert!(!json.contains("source") && !json.contains("params"), "{json}");
    let back: Shader = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back, s);
    // As an effect object written by hand (the form `effect.add` and `effect.set` take).
    let e: crate::Effect =
        serde_json::from_str(r#"{"type": "shader", "pattern": "code", "source": "fract(k * x)", "params": [{"name": "k", "value": 3}]}"#).unwrap();
    let crate::EffectKind::Shader(s) = e.kind else { panic!("{e:?}") };
    assert!(matches!(s.code(), Some(Ok(_))), "{s:?}");
}

#[test]
fn new_code_takes_the_names_it_reads_as_parameters() {
    let src = "// speed of the rings\nlet r = length(x, y) * k;\n0.5 + 0.5 * sin(tau * (r - speed * time + pointer.x)) + 1e-3 + k";
    assert_eq!(crate::shader_param_names(src), ["k", "speed"]);
    // A kept name keeps its value, a new one starts at 1, a name no longer read goes.
    let old = Shader { pattern: ShaderPattern::Code, params: vec![param("speed", 4.0), param("gone", 2.0)], ..Shader::default() };
    let s = old.with_source(src.into());
    assert_eq!(s.params, [param("k", 1.0), param("speed", 4.0)]);
    assert!(matches!(s.code(), Some(Ok(_))), "{s:?}");
    // Broken code is kept as typed, with the names it reads so far.
    let s = old.with_source("speed * (x +".into());
    assert_eq!(s.params, [param("speed", 4.0)]);
    assert!(matches!(s.code(), Some(Err(_))));
    // Code past the length limit isn't read for names; it is kept as typed and refused for its length.
    let long = "k + ".repeat(crate::MAX_SHADER_SOURCE);
    let s = old.with_source(long.clone());
    assert!(s.params.is_empty() && s.source == long);
    assert!(s.code().unwrap().unwrap_err().message.contains("characters"));
}

#[test]
fn an_error_is_a_template_and_its_values() {
    let e = ShaderProgram::check("sin(x, y)", &[]).unwrap_err();
    assert!(e.template.contains("{name}") && !e.template.contains("sin"), "{e:?}");
    assert_eq!(e.message(), "`sin` takes 1 value, not 2");
    assert_eq!(ShaderProgram::compile("sin(x, y)", &[]).unwrap_err().message, e.message());
}
