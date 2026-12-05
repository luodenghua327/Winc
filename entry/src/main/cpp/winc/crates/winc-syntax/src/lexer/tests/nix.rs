//! Nix 与 HCL 的词法测试：缩进字符串的转义、`$$`、跨行的字符串和插值、名字中的 `'` 与 `-`、
//! 路径和数字。

use super::*;

/// 缩进字符串中内嵌 shell 脚本：`''${` 是转义，其后的 `/*` 仍在字符串中，`'';` 后恢复为代码。
#[test]
fn nix_indented_strings_keep_escapes_inside() {
    let sample = [
        "let",
        "  s = ''",
        "    x=\"''${FOO}\"",
        "    \"$dir\"/*)",
        "  '';",
        "in s",
    ];
    let mut state = LineState::Normal;
    let mut lines = Vec::new();
    for line in sample {
        let (tokens, next) = lex("a.nix", line, state);
        lines.push(tokens);
        state = next;
    }
    assert_eq!(
        lines[2],
        [
            ("    x=\"".into(), TokenKind::String),
            ("''$".into(), TokenKind::Escape),
            ("{FOO}\"".into(), TokenKind::String),
        ]
    );
    assert_eq!(lines[3], [("    \"$dir\"/*)".into(), TokenKind::String)]);
    assert_eq!(lines[5], [("in".into(), TokenKind::Keyword)]);
    assert_eq!(state, LineState::Normal);

    let inside = lex("a.nix", "''", LineState::Normal).1;
    let escapes = texts("a.nix", r"'''a''' ''\n ''\'", inside, TokenKind::Escape);
    assert_eq!(escapes, ["'''", "'''", r"''\n", r"''\'"]);
    let (_, next) = lex("a.nix", r"'''a''' ''\n ''\'", inside);
    assert_eq!(next, inside);
}

/// `$$` 是字面字符：其后的 `{` 不开始插值；缩进字符串中的 `''$` 先作为转义，其后的 `${` 仍是
/// 插值。HCL 的 `$${` 同样是字面的 `${`。
#[test]
fn doubled_dollars_do_not_interpolate() {
    let strings = |file: &str, line: &str| texts(file, line, LineState::Normal, TokenKind::String);
    assert_eq!(
        strings("a.nix", r#"a = "$${x}" + ''$${y}'';"#),
        ["\"$${x}\"", "''$${y}''"]
    );
    assert_eq!(strings("a.nix", "b = ''''$${x}'';"), ["''", "${", "}''"]);
    assert_eq!(
        strings("main.tf", r#"a = "$${x} ${y}""#),
        ["\"$${x} ${", "}\""]
    );
}

/// Nix 的双引号字符串可以跨行；名字中的 `'` 不开始字符串（`x''` 是一个名字）。
#[test]
fn nix_strings_span_lines_and_names_take_primes() {
    let (_, next) = lex("a.nix", r#"c = "line1"#, LineState::Normal);
    assert!(next.is_quoted());
    let (tokens, next) = lex("a.nix", r#"line2"; d = true;"#, next);
    assert_eq!(
        tokens,
        [
            ("line2\"".into(), TokenKind::String),
            ("d".into(), TokenKind::Property),
            ("true".into(), TokenKind::Builtin),
        ]
    );
    assert_eq!(next, LineState::Normal);

    let (tokens, next) = lex("a.nix", "f = x: x'' + inputs'.foo;", LineState::Normal);
    assert!(
        tokens.iter().all(|(_, kind)| *kind != TokenKind::String),
        "{tokens:?}"
    );
    assert_eq!(next, LineState::Normal);
}

/// 依次分析 `lines`，返回每行的 token 和行末状态。
fn lex_lines(file: &str, lines: &[&str]) -> Vec<(Vec<(String, TokenKind)>, LineState)> {
    let mut state = LineState::Normal;
    lines
        .iter()
        .map(|line| {
            let (tokens, next) = lex(file, line, state);
            state = next;
            (tokens, next)
        })
        .collect()
}

/// 回归：双引号字符串里跨行的 `${…}` 曾退回字符串扫描：插值里的缩进被当成字符串，
/// 插值里的字符串被当成代码。
#[test]
fn nix_interpolation_spans_lines_in_double_quoted_string() {
    let lines = lex_lines(
        "a.nix",
        &[
            r#"ExecStart = "${pkgs.foo}/bin/foo ${lib.escapeShellArgs ["#,
            r#"  "--flag""#,
            r#"]}";"#,
            "x = 1;",
        ],
    );
    assert_eq!(
        lines[0].0,
        vec![
            ("ExecStart".into(), TokenKind::Property),
            ("\"${".into(), TokenKind::String),
            ("}/bin/foo ${".into(), TokenKind::String),
        ]
    );
    // 插值里是代码，不算在字符串中。
    assert!(!lines[0].1.is_quoted());
    assert_eq!(lines[1].0, vec![("\"--flag\"".into(), TokenKind::String)]);
    assert_eq!(lines[1].1, lines[0].1);
    assert_eq!(lines[2].0, vec![("}\"".into(), TokenKind::String)]);
    assert_eq!(lines[2].1, LineState::Normal);
    assert_eq!(
        lines[3].0,
        vec![
            ("x".into(), TokenKind::Property),
            ("1".into(), TokenKind::Number)
        ]
    );
}

/// 回归：跨行的 `${…}` 里嵌套的缩进字符串曾被当成外层字符串的收尾，其中 shell 通配符的 `/*`
/// 成了一直延续到文件末尾的块注释。
#[test]
fn nix_indented_string_nested_in_multiline_interpolation() {
    let lines = lex_lines(
        "a.nix",
        &[
            "text = ''",
            "  ${lib.optionalString cond ''",
            r#"    rm -rf "$dir"/* && sed 's/"//'"#,
            "  ''}",
            "'';",
            "x = 1;",
        ],
    );
    assert!(lines[0].1.is_quoted());
    assert_eq!(
        lines[1].0,
        vec![
            ("  ${".into(), TokenKind::String),
            ("''".into(), TokenKind::String),
        ]
    );
    assert!(lines[1].1.is_quoted());
    // 内层字符串的内容整行是字符串，奇数个双引号不影响之后的行。
    assert_eq!(
        lines[2].0,
        vec![(
            r#"    rm -rf "$dir"/* && sed 's/"//'"#.into(),
            TokenKind::String
        )]
    );
    assert_eq!(lines[2].1, lines[1].1);
    // 内层字符串收尾后回到插值，插值收尾后回到外层字符串。
    assert!(lines[3].1.is_quoted());
    assert_eq!(lines[4].1, LineState::Normal);
    assert_eq!(
        lines[5].0,
        vec![
            ("x".into(), TokenKind::Property),
            ("1".into(), TokenKind::Number)
        ]
    );
}

/// 跨行的插值里成对的花括号不收尾插值，字符串里的 `}` 不计数。
#[test]
fn nix_multiline_interpolation_counts_braces() {
    let lines = lex_lines("a.nix", &[r#"a = "${ {"#, r#"  x = "}";"#, r#"}.x } b";"#]);
    assert_eq!(
        lines[1].0,
        vec![
            ("x".into(), TokenKind::Property),
            ("\"}\"".into(), TokenKind::String)
        ]
    );
    assert!(!lines[1].1.is_quoted());
    assert_eq!(lines[2].0, vec![("} b\"".into(), TokenKind::String)]);
    assert_eq!(lines[2].1, LineState::Normal);
}

/// Markdown 代码块中跨行的插值：插值结束、字符串收尾之后，后面的代码按 Nix 着色。
#[test]
fn nix_multiline_interpolation_in_markdown_fence() {
    let lines = lex_lines("a.md", &["```nix", r#"a = "${f ["#, r#"]}";"#, "x = 1;"]);
    assert!(lines[1].1.is_quoted());
    assert_eq!(lines[2].1.embedded_language().map(|l| l.id), Some("nix"));
    assert_eq!(
        lines[3].0,
        vec![
            ("x".into(), TokenKind::Property),
            ("1".into(), TokenKind::Number)
        ]
    );
}

/// 跨行的插值里注释照常识别：注释中的括号不计数，引号和 `''` 不打开字符串。
#[test]
fn nix_multiline_interpolation_reads_comments() {
    let lines = lex_lines(
        "a.nix",
        &[
            "text = ''",
            "  ${",
            r#"    # fallback when empty (e.g. "foo" or {"#,
            "    /* note: handle } */ pkgs.hello",
            r#"    /* open " }"#,
            "     still } '' */",
            "  }",
            "'';",
            "x = 1;",
        ],
    );
    assert_eq!(
        lines[2].0,
        vec![(
            r#"# fallback when empty (e.g. "foo" or {"#.into(),
            TokenKind::Comment
        )]
    );
    assert_eq!(lines[2].1, lines[1].1);
    assert_eq!(
        lines[3].0,
        vec![("/* note: handle } */".into(), TokenKind::Comment)]
    );
    assert_eq!(lines[3].1, lines[1].1);
    // 没有结束的块注释连同外层的字符串带到下一行，结束后回到插值的代码。
    assert!(lines[4].1.is_quoted());
    assert_eq!(
        lines[5].0,
        vec![("     still } '' */".into(), TokenKind::Comment)]
    );
    assert_eq!(lines[5].1, lines[1].1);
    assert!(lines[6].1.is_quoted());
    assert_eq!(lines[7].1, LineState::Normal);
    assert_eq!(
        lines[8].0,
        vec![
            ("x".into(), TokenKind::Property),
            ("1".into(), TokenKind::Number)
        ]
    );
}

/// 回归：名字中的 `'` 曾在词法分析时被拆开：末尾的 `''` 被当成缩进字符串的开头，`id' ''` 中的
/// `' '` 被当成字符字面量、吞掉缩进字符串开头的一个引号。
#[test]
fn nix_names_include_primes() {
    let lines = lex_lines(
        "a.nix",
        &[
            r#"s = "${let x'' = 1; in toString 3}";"#,
            "let pkgs'' = pkgs'.extend overlay; in pkgs''",
            "a = ''str''; b = [1''x''];",
            "s = id' ''",
            r#"  "$dir"/*)"#,
            "'';",
            "n = 42;",
        ],
    );
    assert_eq!(
        lines[0].0,
        vec![
            ("s".into(), TokenKind::Property),
            ("\"${".into(), TokenKind::String),
            ("let".into(), TokenKind::Keyword),
            ("x''".into(), TokenKind::Property),
            ("1".into(), TokenKind::Number),
            ("in".into(), TokenKind::Keyword),
            ("toString".into(), TokenKind::Builtin),
            ("3".into(), TokenKind::Number),
            ("}\"".into(), TokenKind::String),
        ]
    );
    assert_eq!(lines[0].1, LineState::Normal);
    assert_eq!(
        lines[1].0,
        vec![
            ("let".into(), TokenKind::Keyword),
            ("pkgs''".into(), TokenKind::Property),
            ("in".into(), TokenKind::Keyword),
        ]
    );
    // 不紧跟在名字之后的 `''` 仍然是字符串，数字之后的也是。
    assert_eq!(
        lines[2].0,
        vec![
            ("a".into(), TokenKind::Property),
            ("''str''".into(), TokenKind::String),
            ("b".into(), TokenKind::Property),
            ("1".into(), TokenKind::Number),
            ("''x''".into(), TokenKind::String),
        ]
    );
    assert_eq!(
        lines[3].0,
        vec![
            ("s".into(), TokenKind::Property),
            ("''".into(), TokenKind::String)
        ]
    );
    assert!(lines[3].1.is_quoted());
    assert!(lines[4].1.is_quoted());
    assert_eq!(lines[5].1, LineState::Normal);
    assert_eq!(
        lines[6].0,
        vec![
            ("n".into(), TokenKind::Property),
            ("42".into(), TokenKind::Number)
        ]
    );
}

/// 回归：`\u{` 之后不是十六进制数时，转义曾一直找到之后的 `}`，把收尾的引号也算进去。
#[test]
fn nix_unicode_brace_escape_does_not_swallow_the_closing_quote() {
    let (tokens, state) = lex("a.nix", r#"a = "\u{"; b = { x = 1; };"#, LineState::Normal);
    assert_eq!(
        tokens,
        vec![
            ("a".into(), TokenKind::Property),
            ("\"".into(), TokenKind::String),
            ("\\u".into(), TokenKind::Escape),
            ("{\"".into(), TokenKind::String),
            ("b".into(), TokenKind::Property),
            ("x".into(), TokenKind::Property),
            ("1".into(), TokenKind::Number),
        ]
    );
    assert_eq!(state, LineState::Normal);
}

#[test]
fn nix_path_ends_before_an_indented_string() {
    for path in ["./example", "dir/sub-dir/file.nix", "/tmp/test+1", "~/file"] {
        let (tokens, state) = lex("a.nix", &format!("[ {path}''"), LineState::Normal);
        assert_eq!(tokens, [("''".into(), TokenKind::String)]);
        assert!(state.is_quoted());
        let (tokens, state) = lex("a.nix", r#"  "$dir"/*)"#, state);
        assert_eq!(tokens, [(r#"  "$dir"/*)"#.into(), TokenKind::String)]);
        assert_eq!(lex("a.nix", "'' ]", state).1, LineState::Normal);
    }
    assert_eq!(
        lex("a.nix", "attrs //more''", LineState::Normal).1,
        LineState::Normal
    );
}

/// 名字中可以有 `-`：其中的关键字、内置名和数字不单独着色，`a-''` 是一个名字而不开始缩进字符串。
#[test]
fn nix_names_include_hyphens() {
    let (tokens, state) = lex(
        "a.nix",
        "foo-in my-import or-else python3-12 a-'' in",
        LineState::Normal,
    );
    assert_eq!(tokens, [("in".into(), TokenKind::Keyword)]);
    assert_eq!(state, LineState::Normal);
}

/// `/` 之后必须是路径字符才是路径：`a//b` 是合并运算符，`a/* c */` 中是注释。
#[test]
fn nix_slashes_need_a_path_character() {
    let (tokens, _) = lex(
        "a.nix",
        "defaults//rec { } // pkgs/* c */",
        LineState::Normal,
    );
    assert_eq!(
        tokens,
        [
            ("rec".into(), TokenKind::Keyword),
            ("/* c */".into(), TokenKind::Comment),
        ]
    );
}

/// 数字只有 Nix 的整数和小数：`0x1f`、`1_000` 只有开头的整数部分是数字。
#[test]
fn nix_numbers_follow_the_nix_lexer() {
    let numbers = texts(
        "a.nix",
        "1.5e-3 + .5 + 1. + 0.25E+2 + 42 + 0x1f + 1_000",
        LineState::Normal,
        TokenKind::Number,
    );
    assert_eq!(numbers, ["1.5e-3", ".5", "1.", "0.25E+2", "42", "0", "1"]);
}

/// 双引号字符串中 `\` 加任意一个字符都是转义，Nix 没有十六进制、Unicode 和八进制转义。
#[test]
fn nix_escapes_are_one_character() {
    let escapes = texts(
        "a.nix",
        r#""\x41 \u{1F600} \123 \${x}""#,
        LineState::Normal,
        TokenKind::Escape,
    );
    assert_eq!(escapes, [r"\x", r"\u", r"\1", r"\$"]);
}

/// `=` 左边的名字和不含插值的字符串是属性名，`=` 可以在行末；比较中的 `==`、带插值的键不算。
#[test]
fn nix_attribute_names_before_equals_are_properties() {
    let properties = |line: &str| texts("a.nix", line, LineState::Normal, TokenKind::Property);
    assert_eq!(properties("a.\"b c\".d-e = 1;"), ["a", "\"b c\"", "d-e"]);
    assert_eq!(properties("foo ="), ["foo"]);
    assert_eq!(properties("{ or = 1; }"), ["or"]);
    assert!(properties("if a == b then c else d").is_empty());
    let (tokens, _) = lex("a.nix", r#""${dyn}" = 1;"#, LineState::Normal);
    assert!(
        tokens.iter().all(|(_, kind)| *kind != TokenKind::Property),
        "{tokens:?}"
    );
}
