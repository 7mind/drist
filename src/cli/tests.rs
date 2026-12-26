use super::*;

fn strings(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|&x| x.to_owned()).collect()
}

fn ep(raw: &[&str], flags: &[&str], values: &[(&str, &str)], free: &[&str]) -> EntrypointArgs {
    EntrypointArgs {
        raw: strings(raw),
        flags: flags
            .iter()
            .map(|&name| RawFlag {
                name: name.to_owned(),
            })
            .collect(),
        values: values.iter().map(|&(n, v)| value(n, v)).collect(),
        free_args: strings(free),
    }
}

fn value(name: &str, value: &str) -> RawValue {
    RawValue {
        name: name.to_owned(),
        value: value.to_owned(),
    }
}

fn flag(name: &str) -> RawFlag {
    RawFlag {
        name: name.to_owned(),
    }
}

fn role(name: &str, parameters: EntrypointArgs) -> RoleArgs {
    RoleArgs {
        role: name.to_owned(),
        role_parameters: parameters,
    }
}

fn parse_ok(args: &[&str]) -> RoleAppArgs {
    match parse(args) {
        Ok(parsed) => parsed,
        Err(e) => panic!("parse({args:?}): {e}"),
    }
}

// Transcribed from upstream CliParserTest (izumi 27fc6cf7,
// fundamentals/fundamentals-platform/src/test/scala/izumi/fundamentals/platform/cli/CliParserTest.scala).
#[test]
fn upstream_cli_parser_test() {
    let global = ep(
        &["--help", "--x=y", "--logs=json"],
        &["help"],
        &[("x", "y"), ("logs", "json")],
        &[],
    );
    let cases: Vec<(Vec<&str>, RoleAppArgs)> = vec![
        (
            vec![
                "--help",
                "--x=y",
                "--logs=json",
                ":role1",
                "--config=xxx",
                "arg1",
                "arg2",
                ":role2",
            ],
            RoleAppArgs {
                global_parameters: global.clone(),
                roles: vec![
                    role(
                        "role1",
                        ep(
                            &["--config=xxx", "arg1", "arg2"],
                            &[],
                            &[("config", "xxx")],
                            &["arg1", "arg2"],
                        ),
                    ),
                    role("role2", EntrypointArgs::default()),
                ],
            },
        ),
        (
            vec![
                "--help",
                "--x=y",
                "--logs=json",
                ":role1",
                "--config=xxx",
                "arg1",
                "arg2",
                "--yyy=zzz",
                ":role2",
            ],
            RoleAppArgs {
                global_parameters: global.clone(),
                roles: vec![
                    role(
                        "role1",
                        ep(
                            &["--config=xxx", "arg1", "arg2", "--yyy=zzz"],
                            &[],
                            &[("config", "xxx"), ("yyy", "zzz")],
                            &["arg1", "arg2"],
                        ),
                    ),
                    role("role2", EntrypointArgs::default()),
                ],
            },
        ),
        (
            vec![
                "--help",
                "--x=y",
                "--logsjson",
                ":role1",
                "--",
                "--config=xxx",
                "arg1",
                "arg2",
                "--yyy=zzz",
                ":role2",
            ],
            RoleAppArgs {
                global_parameters: ep(
                    &["--help", "--x=y", "--logsjson"],
                    &["help", "logsjson"],
                    &[("x", "y")],
                    &[],
                ),
                roles: vec![
                    role(
                        "role1",
                        ep(
                            &["--", "--config=xxx", "arg1", "arg2", "--yyy=zzz"],
                            &[],
                            &[],
                            &["--config=xxx", "arg1", "arg2", "--yyy=zzz"],
                        ),
                    ),
                    role("role2", EntrypointArgs::default()),
                ],
            },
        ),
        (
            vec![
                "-x", "-aa", "bb", "-x", ":role1", "-x", "-x", "y", "-x", "--xx=yy",
            ],
            RoleAppArgs {
                global_parameters: ep(
                    &["-x", "-aa", "bb", "-x"],
                    &["x", "x"],
                    &[("aa", "bb")],
                    &[],
                ),
                roles: vec![role(
                    "role1",
                    ep(
                        &["-x", "-x", "y", "-x", "--xx=yy"],
                        &["x", "x"],
                        &[("x", "y"), ("xx", "yy")],
                        &[],
                    ),
                )],
            },
        ),
        (
            vec![":init", "./tmp"],
            RoleAppArgs {
                global_parameters: EntrypointArgs::default(),
                roles: vec![role("init", ep(&["./tmp"], &[], &[], &["./tmp"]))],
            },
        ),
        (
            vec![":init", "--target=./tmp"],
            RoleAppArgs {
                global_parameters: EntrypointArgs::default(),
                roles: vec![role(
                    "init",
                    ep(&["--target=./tmp"], &[], &[("target", "./tmp")], &[]),
                )],
            },
        ),
        (
            vec![":init", "-t", "./tmp"],
            RoleAppArgs {
                global_parameters: EntrypointArgs::default(),
                roles: vec![role(
                    "init",
                    ep(&["-t", "./tmp"], &[], &[("t", "./tmp")], &[]),
                )],
            },
        ),
    ];
    for (args, want) in cases {
        assert_eq!(parse_ok(&args), want, "parse({args:?})");
    }
    assert_eq!(parse_ok(&["-x"]).global_parameters.flags, vec![flag("x")]);
    assert_eq!(
        parse_ok(&["-x", "value"]).global_parameters.values,
        vec![value("x", "value")]
    );
    assert_eq!(
        parse_ok(&["--x=value"]).global_parameters.values,
        vec![value("x", "value")]
    );
}

// The rules that the module documentation states.
#[test]
fn parse_rules() {
    // a role starts wherever its name stands, also after "--"
    let got = parse_ok(&[":a", "--", "x", ":b", "y"]);
    assert_eq!(got.roles.len(), 2, "a role after --: {got:?}");
    assert_eq!(got.roles[1].role, "b");
    assert_eq!(got.roles[0].role_parameters.free_args, strings(&["x"]));

    // a lone colon is an argument, and a role name may contain colons
    let got = parse_ok(&[":", ":a:b", ":"]);
    assert_eq!(got.global_parameters.free_args, strings(&[":"]));
    assert_eq!(got.roles[0].role, "a:b");
    assert_eq!(got.roles[0].role_parameters.free_args, strings(&[":"]));

    // "--name value" is a value too; a single dash never splits at "="
    let got = parse_ok(&["--name", "value", "-a=b", "free"]);
    assert_eq!(
        got.global_parameters.values,
        vec![value("name", "value"), value("a=b", "free")]
    );
    assert!(got.global_parameters.free_args.is_empty());

    // free arguments and options interleave; a flag at the end stays a flag
    let g = parse_ok(&["one", "-f", "--g", "--h=1", "two", "-k"]).global_parameters;
    assert_eq!(g.free_args, strings(&["one", "two"]));
    assert_eq!(g.flags, vec![flag("f"), flag("g"), flag("k")]);
    assert_eq!(g.values, vec![value("h", "1")]);

    // only the first "=" splits; names and values may be empty
    let g = parse_ok(&["--a=b=c", "--=v", "--x=", "-"]).global_parameters;
    assert_eq!(
        g.values,
        vec![value("a", "b=c"), value("", "v"), value("x", "")]
    );
    assert_eq!(g.flags, vec![flag("")]);

    // nothing at all
    let got = parse_ok(&[]);
    assert!(got.roles.is_empty() && got.global_parameters.raw.is_empty());

    // the arguments are kept as they were given
    let got = parse_ok(&["-a", ":r", "--", "-b"]);
    assert_eq!(got.global_parameters.raw, strings(&["-a"]));
    assert_eq!(got.roles[0].role_parameters.raw, strings(&["--", "-b"]));
}

#[test]
fn duplicated_roles() {
    let args = [":b", "-x", ":a", ":b", ":c", ":a", ":a"];
    let err = parse(&args).expect_err("roles a and b are named twice");
    assert_eq!(err.roles, strings(&["a", "b"]));
    assert_eq!(
        err.parsed.roles.len(),
        6,
        "the arguments are returned with the refusal: {err:?}"
    );
}

#[test]
fn parser_def() {
    let mut def = ParserDef::new();
    let listen = def.arg("listen", "l", "address", "<addr>");
    let verbose = def.flag("verbose", "v", "more output");
    let plain = def.flag("plain", "", "no short name");
    assert_eq!(def.validate(), Ok(()));
    assert!(!def.is_empty());
    assert_eq!(
        def.enumerate(),
        &[listen.clone(), verbose.clone(), plain.clone()]
    );
    for (d, name, want) in [
        (&listen, "listen", true),
        (&listen, "l", true),
        (&listen, "li", false),
        (&plain, "plain", true),
        (&plain, "", false),
    ] {
        assert_eq!(d.matches(name), want, "{d} matches {name:?}");
    }
    // an empty short name, which only a literal can make, is no name either
    let literal = ArgDef {
        long: "plain".to_owned(),
        short: Some(String::new()),
        ..ArgDef::default()
    };
    assert!(!literal.matches(""));
    assert_eq!(literal.to_string(), plain.to_string());

    assert_eq!(listen.to_string(), "-l, --listen");
    assert_eq!(verbose.to_string(), "-v, -verbose");
    assert_eq!(plain.to_string(), "-plain");

    let args = parse_ok(&["-l", "a", "--verbose", "--listen=b", "-x", "c", "-v"]).global_parameters;
    assert_eq!(args.find_value(&listen), Some(&value("l", "a")));
    assert_eq!(
        args.find_values(&listen),
        vec![&value("l", "a"), &value("listen", "b")]
    );
    assert_eq!(args.find_value(&verbose), None);
    assert!(args.has_flag(&verbose));
    assert!(!args.has_flag(&plain));
    assert!(!args.has_flag(&listen));
    assert!(args.find_values(&plain).is_empty());

    // an empty definition declares nothing and can be asked everything
    let none = ParserDef::default();
    assert!(none.is_empty());
    assert!(none.enumerate().is_empty());
    assert_eq!(none.validate(), Ok(()));
    assert_eq!(none.check(&EntrypointArgs::default(), false), Ok(()));
}

#[test]
fn parser_def_mistakes() {
    fn dashes(kind: NameKind, name: &str) -> DeclarationMistake {
        DeclarationMistake::Dashes {
            kind,
            name: name.to_owned(),
        }
    }
    fn forbidden(kind: NameKind, name: &str) -> DeclarationMistake {
        DeclarationMistake::ForbiddenCharacter {
            kind,
            name: name.to_owned(),
        }
    }
    fn twice(name: &str) -> DeclarationMistake {
        DeclarationMistake::DeclaredTwice {
            name: name.to_owned(),
        }
    }
    type Declare = fn(&mut ParserDef);
    let cases: Vec<(DeclarationMistake, Declare)> = vec![
        (DeclarationMistake::MissingName, |d| {
            d.flag("", "x", "");
        }),
        (dashes(NameKind::Long, "--port"), |d| {
            d.arg("--port", "", "", "");
        }),
        (dashes(NameKind::Short, "-p"), |d| {
            d.arg("port", "-p", "", "");
        }),
        (forbidden(NameKind::Long, "a=b"), |d| {
            d.flag("a=b", "", "");
        }),
        (forbidden(NameKind::Short, "a b"), |d| {
            d.flag("ab", "a b", "");
        }),
        (
            DeclarationMistake::SameShortAndLong {
                name: "x".to_owned(),
            },
            |d| {
                d.flag("x", "x", "");
            },
        ),
        (twice("port"), |d| {
            d.arg("port", "", "", "");
            d.flag("port", "", "");
        }),
        (twice("p"), |d| {
            d.arg("port", "p", "", "");
            d.flag("path", "p", "");
        }),
        (twice("u"), |d| {
            d.arg("use", "u", "", "");
            d.flag("u", "", "");
        }),
    ];
    for (want, declare) in cases {
        let mut def = ParserDef::new();
        declare(&mut def);
        match def.validate() {
            Err(e) => assert!(e.mistakes.contains(&want), "want {want:?}, got {e:?}"),
            Ok(()) => panic!("want {want:?}, got no mistake"),
        }
    }
    // a correct definition after a faulty one does not hide the fault, and the fault does not
    // spread
    let mut def = ParserDef::new();
    def.flag("", "", "");
    def.flag("fine", "f", "");
    assert_eq!(
        def.validate(),
        Err(DeclarationErrors {
            mistakes: vec![DeclarationMistake::MissingName]
        })
    );
}

#[test]
fn check() {
    let mut def = ParserDef::new();
    let listen = def.arg("listen", "l", "address", "<addr>");
    let verbose = def.flag("verbose", "v", "more output");

    let ok = parse_ok(&["-l", "a", "--listen=b", "-v", "--verbose"]).global_parameters;
    assert_eq!(def.check(&ok, false), Ok(()), "valid arguments");
    assert_eq!(
        def.check(&parse_ok(&["-v", "--", "x", "y"]).global_parameters, true),
        Ok(()),
        "free arguments where they are accepted"
    );

    let unknown = |name: &str| UsageProblem::UnknownOption {
        name: name.to_owned(),
    };
    let missing = UsageProblem::MissingValue {
        option: listen.clone(),
    };
    let given = |v: &str| UsageProblem::UnexpectedValue {
        option: verbose.clone(),
        value: v.to_owned(),
    };
    let unexpected = |args: &[&str]| UsageProblem::UnexpectedArguments {
        args: strings(args),
    };
    let cases: Vec<(Vec<&str>, bool, Vec<UsageProblem>)> = vec![
        (vec!["-x"], false, vec![unknown("x")]),
        (vec!["--y=1"], false, vec![unknown("y")]),
        (vec!["-l"], false, vec![missing.clone()]),
        (vec!["--listen"], false, vec![missing.clone()]),
        (vec!["-v", "file"], true, vec![given("file")]),
        (vec!["--verbose=1"], false, vec![given("1")]),
        (vec!["a", "b"], false, vec![unexpected(&["a", "b"])]),
        (
            vec!["x", "-q", "--z=1", "-l"],
            false,
            vec![
                unknown("q"),
                missing.clone(),
                unknown("z"),
                unexpected(&["x"]),
            ],
        ),
    ];
    for (args, free, want) in cases {
        let got = def.check(&parse_ok(&args).global_parameters, free);
        assert_eq!(got, Err(UsageError { problems: want }), "check({args:?})");
    }
}

/// A deterministic generator of arguments: pieces that the parser tells apart, multi-byte
/// characters next to every delimiter, and empty arguments.
struct Arguments {
    state: u64,
}

impl Arguments {
    const PIECES: &'static [&'static str] = &[
        "", ":", "-", "--", "=", "x", "é", "日本", "🦀", "\u{301}", " ", "\0", "\u{ffff}",
    ];
    const MAX_PIECES: u64 = 5;
    const MAX_ARGS: u64 = 12;

    fn next(&mut self, bound: u64) -> u64 {
        // xorshift64*
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        self.state.wrapping_mul(0x2545_f491_4f6c_dd1d) % bound
    }

    fn argument(&mut self) -> String {
        let pieces = self.next(Self::MAX_PIECES + 1);
        (0..pieces)
            .map(|_| Self::PIECES[self.next(Self::PIECES.len() as u64) as usize])
            .collect()
    }

    fn command_line(&mut self) -> Vec<String> {
        let len = self.next(Self::MAX_ARGS + 1);
        (0..len).map(|_| self.argument()).collect()
    }
}

#[test]
fn parse_accounts_for_every_argument() {
    const COMMAND_LINES: usize = 50_000;
    let mut generator = Arguments {
        state: 0x9e37_79b9_7f4a_7c15,
    };
    for _ in 0..COMMAND_LINES {
        let args = generator.command_line();
        let parsed = match parse(&args) {
            Ok(parsed) => parsed,
            Err(e) => e.parsed,
        };
        let mut again = parsed.global_parameters.raw.clone();
        for r in &parsed.roles {
            assert!(!r.role.is_empty(), "a role without a name in {args:?}");
            again.push(format!(":{}", r.role));
            again.extend(r.role_parameters.raw.iter().cloned());
        }
        assert_eq!(again, args, "parsed as {parsed:?}");
        let sections = std::iter::once(&parsed.global_parameters)
            .chain(parsed.roles.iter().map(|r| &r.role_parameters));
        for section in sections {
            assert!(
                section
                    .raw
                    .iter()
                    .all(|a| a.len() <= 1 || !a.starts_with(':')),
                "a role marker inside a section of {args:?}"
            );
        }
    }
}
