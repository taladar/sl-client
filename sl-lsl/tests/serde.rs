//! Integration tests for `sl-lsl`'s optional serde support: the grid's symbol
//! table, a parsed script, its diagnostics and its token stream each survive a
//! JSON round trip unchanged.
//!
//! Tests return `Result<(), String>` and surface failures with `Err` rather
//! than `panic!`, which the workspace's clippy config denies even in tests.

#![cfg(feature = "serde")]

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use sl_lsl::ast::TypeName;
    use sl_lsl::{
        Diagnostic, LslArgument, LslConstant, LslEvent, LslFunction, LslKeyword, LslSyntax, Parse,
        SpannedToken, analyze, lex, parse,
    };

    /// Serializes `value` to JSON and reads it back.
    fn round_trip<T>(value: &T) -> Result<T, String>
    where
        T: serde::Serialize + serde::de::DeserializeOwned,
    {
        let json = serde_json::to_string(value).map_err(|error| error.to_string())?;
        serde_json::from_str(&json).map_err(|error| format!("{error} in {json}"))
    }

    /// A library argument with a known type and no tooltip.
    fn arg(name: &str, ty: TypeName) -> LslArgument {
        LslArgument {
            name: name.to_owned(),
            arg_type: Some(ty),
            tooltip: None,
        }
    }

    /// A table with every group populated and every optional field used at
    /// least once, set and unset.
    fn library() -> LslSyntax {
        let mut syntax = LslSyntax::default();
        let _prev = syntax.functions.insert(
            "llSay".to_owned(),
            LslFunction {
                return_type: None,
                arguments: vec![
                    arg("channel", TypeName::Integer),
                    LslArgument {
                        name: "msg".to_owned(),
                        arg_type: None,
                        tooltip: Some("The text to say.".to_owned()),
                    },
                ],
                energy: Some(10.0),
                sleep: Some(0.2),
                tooltip: Some("Says msg on channel.".to_owned()),
                deprecated: false,
                god_mode: false,
            },
        );
        let _prev = syntax.functions.insert(
            "llGodLikeRezObject".to_owned(),
            LslFunction {
                return_type: Some(TypeName::Key),
                arguments: vec![
                    arg("inventory", TypeName::Key),
                    arg("pos", TypeName::Vector),
                ],
                deprecated: true,
                god_mode: true,
                ..LslFunction::default()
            },
        );
        let _prev = syntax.constants.insert(
            "PI".to_owned(),
            LslConstant {
                constant_type: Some(TypeName::Float),
                value: Some("3.14159265".to_owned()),
                tooltip: Some("3.14159265 - The number of radians in a semi-circle.".to_owned()),
                ..LslConstant::default()
            },
        );
        let _prev = syntax.events.insert(
            "touch_start".to_owned(),
            LslEvent {
                arguments: vec![arg("num_detected", TypeName::Integer)],
                tooltip: Some("Raised when a user first touches the object.".to_owned()),
                ..LslEvent::default()
            },
        );
        let _prev = syntax.controls.insert(
            "jump".to_owned(),
            LslKeyword {
                tooltip: Some("jump label;".to_owned()),
                ..LslKeyword::default()
            },
        );
        let _prev = syntax
            .types
            .insert("rotation".to_owned(), LslKeyword::default());
        syntax
    }

    /// A script touching most of the grammar, with one syntax error so the
    /// recovered placeholders and the error list are carried as well.
    const SCRIPT: &str = r#"
integer count = 0;
vector offset = <1.0, 2.5, -3.0>;
list names = ["a", "b"];

string greet(string who, integer times)
{
    string out = "";
    while (times-- > 0) {
        out += "hi " + who;
    }
    return out;
}

default
{
    state_entry()
    {
        llSay(0, greet((string)llGetOwner(), 2));
        rotation r = ZERO_ROTATION;
        r.s = 1.0;
        for (count = 0; count < 3; ++count) jump done;
        @done;
        if (count == 3) state other; else count = -count;
        float broken = ;
    }
}

state other
{
    touch_start(integer n) { do { n /= 2; } while (n); }
}
"#;

    /// The whole symbol table comes back equal.
    #[test]
    fn a_symbol_table_survives_json() -> Result<(), String> {
        let syntax = library();
        assert_eq!(round_trip(&syntax)?, syntax);
        Ok(())
    }

    /// The serde form of an entry: a type is its keyword's variant name, and an
    /// absent optional field is `null`.
    #[test]
    fn a_function_entry_has_a_pinned_json_form() -> Result<(), String> {
        let function = LslFunction {
            return_type: Some(TypeName::Key),
            arguments: vec![arg("id", TypeName::Key)],
            ..LslFunction::default()
        };
        let json = serde_json::to_value(&function).map_err(|error| error.to_string())?;
        assert_eq!(
            json,
            serde_json::json!({
                "return_type": "Key",
                "arguments": [{ "name": "id", "arg_type": "Key", "tooltip": null }],
                "energy": null,
                "sleep": null,
                "tooltip": null,
                "deprecated": false,
                "god_mode": false,
            })
        );
        Ok(())
    }

    /// A parse, syntax tree and recovered errors alike, comes back equal.
    #[test]
    fn a_parse_survives_json() -> Result<(), String> {
        let parsed: Parse = parse(SCRIPT);
        if parsed.errors.is_empty() {
            return Err("the fixture should carry a syntax error".to_owned());
        }
        assert_eq!(round_trip(&parsed)?, parsed);
        Ok(())
    }

    /// The semantic pass's findings come back equal.
    #[test]
    fn diagnostics_survive_json() -> Result<(), String> {
        let parsed = parse("default { state_entry() { llNoSuchFunction(); } }");
        let diagnostics: Vec<Diagnostic> = analyze(&parsed.script, &library());
        if diagnostics.is_empty() {
            return Err("the fixture should raise a diagnostic".to_owned());
        }
        assert_eq!(round_trip(&diagnostics)?, diagnostics);
        Ok(())
    }

    /// The token stream, spans included, comes back equal.
    #[test]
    fn a_token_stream_survives_json() -> Result<(), String> {
        let tokens: Vec<SpannedToken> = lex(SCRIPT);
        assert_eq!(round_trip(&tokens)?, tokens);
        Ok(())
    }
}
