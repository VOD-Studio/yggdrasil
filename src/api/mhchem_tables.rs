// mhchem 状态机转移表 + 机器局部动作（由 mhchem.rs `include!`）。
// 数据机械移植自 mhchemParser 4.2.2 的 `stateMachines`。

fn task(acts: &[(&str, Option<&str>)], next: Option<&str>, revisit: bool, cont: bool) -> Task {
    Task {
        actions: acts
            .iter()
            .map(|(t, o)| ActionRef {
                type_: (*t).to_string(),
                option: o.map(str::to_string),
            })
            .collect(),
        next_state: next.map(str::to_string),
        revisit,
        to_continue: cont,
    }
}

fn raw(patterns: &'static str, states: &'static str, task: Task) -> RawEntry {
    RawEntry {
        patterns,
        states,
        task,
    }
}

fn node(type_: &str) -> Parsed {
    Parsed::N(NodeData {
        type_: type_.into(),
        ..Default::default()
    })
}

fn node_p1(type_: &str, p1: Field) -> Parsed {
    Parsed::N(NodeData {
        type_: type_.into(),
        p1: Some(p1),
        ..Default::default()
    })
}

fn node_p2(type_: &str, p1: Field, p2: Field) -> Parsed {
    Parsed::N(NodeData {
        type_: type_.into(),
        p1: Some(p1),
        p2: Some(p2),
        ..Default::default()
    })
}

fn node_kind(type_: &str, kind_: &str) -> Parsed {
    Parsed::N(NodeData {
        type_: type_.into(),
        kind_: Some(kind_.into()),
        ..Default::default()
    })
}

macro_rules! mh_act {
    ($t:literal) => { ($t, None) };
    ($t:literal : $o:literal) => { ($t, Some($o)) };
}

macro_rules! mh_opt {
    () => { None };
    ($v:literal) => { Some($v) };
}

macro_rules! mh_bool {
    () => { false };
    ($v:literal) => { $v };
}

macro_rules! r {
    ($p:literal, $s:literal => [$($t:literal $(: $o:literal)?),* $(,)?] $(-> $n:literal)? $(, rev = $rv:literal)? $(, cont = $ct:literal)?) => {
        raw($p, $s, task(&[$(mh_act!($t $(: $o)?)),*], mh_opt!($($n)?), mh_bool!($($rv)?), mh_bool!($($ct)?)))
    };
}

macro_rules! machine {
    ($name:ident => [$($e:expr),* $(,)?]) => {
        static $name: LazyLock<HashMap<String, Vec<Transition>>> =
            LazyLock::new(|| build_transitions(&[$($e),*]));
    };
}

fn transitions_for(machine: &str) -> &'static HashMap<String, Vec<Transition>> {
    match machine {
        "ce" => &CE,
        "a" => &A,
        "o" => &O,
        "text" => &TEXT,
        "pq" => &PQ,
        "bd" => &BD,
        "oxidation" => &OXIDATION,
        "tex-math" => &TEX_MATH,
        "tex-math tight" => &TEX_MATH_TIGHT,
        "9,9" => &NUM99,
        "pu" => &PU,
        "pu-2" => &PU2,
        "pu-9,9" => &PU99,
        _ => &CE,
    }
}

machine!(CE => [
    r!("empty", "*" => ["output"]),
    r!("else", "0|1|2" => ["beginsWithBond=false"], rev = true, cont = true),
    r!("oxidation$", "0" => ["oxidation-output"]),
    r!("CMT", "r" => ["rdt="] -> "rt"),
    r!("CMT", "rd" => ["rqt="] -> "rdt"),
    r!("arrowUpDown", "0|1|2|as" => ["sb=false", "output", "operator"] -> "1"),
    r!("uprightEntities", "0|1|2" => ["o=", "output"] -> "1"),
    r!("orbital", "0|1|2|3" => ["o="] -> "o"),
    r!("->", "0|1|2|3" => ["r="] -> "r"),
    r!("->", "a|as" => ["output", "r="] -> "r"),
    r!("->", "*" => ["output", "r="] -> "r"),
    r!("+", "o" => ["d= kv"] -> "d"),
    r!("+", "d|D" => ["d="] -> "d"),
    r!("+", "q" => ["d="] -> "qd"),
    r!("+", "qd|qD" => ["d="] -> "qd"),
    r!("+", "dq" => ["output", "d="] -> "d"),
    r!("+", "3" => ["sb=false", "output", "operator"] -> "0"),
    r!("amount", "0|2" => ["a="] -> "a"),
    r!("pm-operator", "0|1|2|a|as" => ["sb=false", "output", "operator": "\\pm"] -> "0"),
    r!("operator", "0|1|2|a|as" => ["sb=false", "output", "operator"] -> "0"),
    r!("-$", "o|q" => ["charge or bond", "output"] -> "qd"),
    r!("-$", "d" => ["d="] -> "d"),
    r!("-$", "D" => ["output", "bond": "-"] -> "3"),
    r!("-$", "q" => ["d="] -> "qd"),
    r!("-$", "qd" => ["d="] -> "qd"),
    r!("-$", "qD|dq" => ["output", "bond": "-"] -> "3"),
    r!("-9", "3|o" => ["output", "insert": "hyphen"] -> "3"),
    r!("- orbital overlap", "o" => ["output", "insert": "hyphen"] -> "2"),
    r!("- orbital overlap", "d" => ["output", "insert": "hyphen"] -> "2"),
    r!("-", "0|1|2" => ["output": "1", "beginsWithBond=true", "bond": "-"] -> "3"),
    r!("-", "3" => ["bond": "-"]),
    r!("-", "a" => ["output", "insert": "hyphen"] -> "2"),
    r!("-", "as" => ["output": "2", "bond": "-"] -> "3"),
    r!("-", "b" => ["b="]),
    r!("-", "o" => ["- after o/d": "false"] -> "2"),
    r!("-", "q" => ["- after o/d": "false"] -> "2"),
    r!("-", "d|qd|dq" => ["- after o/d": "true"] -> "2"),
    r!("-", "D|qD|p" => ["output", "bond": "-"] -> "3"),
    r!("amount2", "1|3" => ["a="] -> "a"),
    r!("letters", "0|1|2|3|a|as|b|p|bp|o" => ["o="] -> "o"),
    r!("letters", "q|dq" => ["output", "o="] -> "o"),
    r!("letters", "d|D|qd|qD" => ["o after d"] -> "o"),
    r!("digits", "o" => ["q="] -> "q"),
    r!("digits", "d|D" => ["q="] -> "dq"),
    r!("digits", "q" => ["output", "o="] -> "o"),
    r!("digits", "a" => ["o="] -> "o"),
    r!("space A", "b|p|bp" => []),
    r!("space", "a" => [] -> "as"),
    r!("space", "0" => ["sb=false"]),
    r!("space", "1|2" => ["sb=true"]),
    r!("space", "r|rt|rd|rdt|rdq" => ["output"] -> "0"),
    r!("space", "*" => ["output", "sb=true"] -> "1"),
    r!("1st-level escape", "1|2" => ["output", "insert+p1": "1st-level escape"]),
    r!("1st-level escape", "*" => ["output", "insert+p1": "1st-level escape"] -> "0"),
    r!("[(...)]", "r|rt" => ["rd="] -> "rd"),
    r!("[(...)]", "rd|rdt" => ["rq="] -> "rdq"),
    r!("...", "o|d|D|dq|qd|qD" => ["output", "bond": "..."] -> "3"),
    r!("...", "*" => ["output": "1", "insert": "ellipsis"] -> "1"),
    r!(". __* ", "*" => ["output", "insert": "addition compound"] -> "1"),
    r!("state of aggregation $", "*" => ["output", "state of aggregation"] -> "1"),
    r!("{[(", "a|as|o" => ["o=", "output", "parenthesisLevel++"] -> "2"),
    r!("{[(", "0|1|2|3" => ["o=", "output", "parenthesisLevel++"] -> "2"),
    r!("{[(", "*" => ["output", "o=", "output", "parenthesisLevel++"] -> "2"),
    r!(")]}", "0|1|2|3|b|p|bp|o" => ["o=", "parenthesisLevel--"] -> "o"),
    r!(")]}", "a|as|d|D|q|qd|qD|dq" => ["output", "o=", "parenthesisLevel--"] -> "o"),
    r!(", ", "*" => ["output", "comma"] -> "0"),
    r!("^_", "*" => []),
    r!("^{(...)}|^($...$)", "0|1|2|as" => ["b="] -> "b"),
    r!("^{(...)}|^($...$)", "p" => ["b="] -> "bp"),
    r!("^{(...)}|^($...$)", "3|o" => ["d= kv"] -> "D"),
    r!("^{(...)}|^($...$)", "q" => ["d="] -> "qD"),
    r!("^{(...)}|^($...$)", "d|D|qd|qD|dq" => ["output", "d="] -> "D"),
    r!("^a|^\\x{}{}|^\\x{}|^\\x|'", "0|1|2|as" => ["b="] -> "b"),
    r!("^a|^\\x{}{}|^\\x{}|^\\x|'", "p" => ["b="] -> "bp"),
    r!("^a|^\\x{}{}|^\\x{}|^\\x|'", "3|o" => ["d= kv"] -> "d"),
    r!("^a|^\\x{}{}|^\\x{}|^\\x|'", "q" => ["d="] -> "qd"),
    r!("^a|^\\x{}{}|^\\x{}|^\\x|'", "d|qd|D|qD" => ["d="]),
    r!("^a|^\\x{}{}|^\\x{}|^\\x|'", "dq" => ["output", "d="] -> "d"),
    r!("_{(state of aggregation)}$", "d|D|q|qd|qD|dq" => ["output", "q="] -> "q"),
    r!("_{(...)}|_($...$)|_9|_\\x{}{}|_\\x{}|_\\x", "0|1|2|as" => ["p="] -> "p"),
    r!("_{(...)}|_($...$)|_9|_\\x{}{}|_\\x{}|_\\x", "b" => ["p="] -> "bp"),
    r!("_{(...)}|_($...$)|_9|_\\x{}{}|_\\x{}|_\\x", "3|o" => ["q="] -> "q"),
    r!("_{(...)}|_($...$)|_9|_\\x{}{}|_\\x{}|_\\x", "d|D" => ["q="] -> "dq"),
    r!("_{(...)}|_($...$)|_9|_\\x{}{}|_\\x{}|_\\x", "q|qd|qD|dq" => ["output", "q="] -> "q"),
    r!("=<>", "0|1|2|3|a|as|o|q|d|D|qd|qD|dq" => ["output": "2", "bond"] -> "3"),
    r!("#", "0|1|2|3|a|as|o" => ["output": "2", "bond": "#"] -> "3"),
    r!("{}^", "*" => ["output": "1", "insert": "tinySkip"] -> "1"),
    r!("{}", "*" => ["output": "1"] -> "1"),
    r!("{...}", "0|1|2|3|a|as|b|p|bp" => ["o="] -> "o"),
    r!("{...}", "o|d|D|q|qd|qD|dq" => ["output", "o="] -> "o"),
    r!("$...$", "a" => ["a="]),
    r!("$...$", "0|1|2|3|as|b|p|bp|o" => ["o="] -> "o"),
    r!("$...$", "as|o" => ["o="]),
    r!("$...$", "q|d|D|qd|qD|dq" => ["output", "o="] -> "o"),
    r!("\\bond{(...)}", "*" => ["output": "2", "bond"] -> "3"),
    r!("\\frac{(...)}", "*" => ["output": "1", "frac-output"] -> "3"),
    r!("\\overset{(...)}", "*" => ["output": "2", "overset-output"] -> "3"),
    r!("\\underset{(...)}", "*" => ["output": "2", "underset-output"] -> "3"),
    r!("\\underbrace{(...)}", "*" => ["output": "2", "underbrace-output"] -> "3"),
    r!("\\color{(...)}{(...)}", "*" => ["output": "2", "color-output"] -> "3"),
    r!("\\color{(...)}", "*" => ["output": "2", "color0-output"]),
    r!("\\ce{(...)}", "*" => ["output": "2", "ce"] -> "3"),
    r!("\\,", "*" => ["output": "1", "copy"] -> "1"),
    r!("\\pu{(...)}", "*" => ["output", "write": "{", "pu", "write": "}"] -> "3"),
    r!("\\x{}{}|\\x{}|\\x", "0|1|2|3|a|as|b|p|bp|o|c0" => ["o=", "output"] -> "3"),
    r!("\\x{}{}|\\x{}|\\x", "*" => ["output", "o=", "output"] -> "3"),
    r!("others", "*" => ["output": "1", "copy"] -> "3"),
    r!("else2", "a" => ["a to o"] -> "o", rev = true),
    r!("else2", "as" => ["output", "sb=true"] -> "1", rev = true),
    r!("else2", "r|rt|rd|rdt|rdq" => ["output"] -> "0", rev = true),
    r!("else2", "*" => ["output", "copy"] -> "3", rev = true),
]);

machine!(A => [
    r!("empty", "*" => []),
    r!("1/2$", "0" => ["1/2"]),
    r!("else", "0" => [] -> "1", rev = true),
    r!("${(...)}$__$(...)$", "*" => ["tex-math tight"] -> "1"),
    r!(",", "*" => ["insert": "commaDecimal"]),
    r!("else2", "*" => ["copy"]),
]);

machine!(O => [
    r!("empty", "*" => []),
    r!("1/2$", "0" => ["1/2"]),
    r!("else", "0" => [] -> "1", rev = true),
    r!("letters", "*" => ["rm"]),
    r!("\\ca", "*" => ["insert": "circa"]),
    r!("\\pu{(...)}", "*" => ["write": "{", "pu", "write": "}"]),
    r!("\\x{}{}|\\x{}|\\x", "*" => ["copy"]),
    r!("${(...)}$__$(...)$", "*" => ["tex-math"]),
    r!("{(...)}", "*" => ["write": "{", "text", "write": "}"]),
    r!("else2", "*" => ["copy"]),
]);

machine!(TEXT => [
    r!("empty", "*" => ["output"]),
    r!("{...}", "*" => ["text="]),
    r!("${(...)}$__$(...)$", "*" => ["tex-math"]),
    r!("\\greek", "*" => ["output", "rm"]),
    r!("\\pu{(...)}", "*" => ["output", "write": "{", "pu", "write": "}"]),
    r!("\\,|\\x{}{}|\\x{}|\\x", "*" => ["output", "copy"]),
    r!("else", "*" => ["text="]),
]);

machine!(PQ => [
    r!("empty", "*" => []),
    r!("state of aggregation $", "*" => ["state of aggregation"]),
    r!("i$", "0" => [] -> "!f", rev = true),
    r!("(KV letters),", "0" => ["rm"] -> "0"),
    r!("formula$", "0" => [] -> "f", rev = true),
    r!("1/2$", "0" => ["1/2"]),
    r!("else", "0" => [] -> "!f", rev = true),
    r!("${(...)}$__$(...)$", "*" => ["tex-math"]),
    r!("{(...)}", "*" => ["text"]),
    r!("a-z", "f" => ["tex-math"]),
    r!("letters", "*" => ["rm"]),
    r!("-9.,9", "*" => ["9,9"]),
    r!(",", "*" => ["insert+p1": "comma enumeration S"]),
    r!("\\color{(...)}{(...)}", "*" => ["color-output"]),
    r!("\\color{(...)}", "*" => ["color0-output"]),
    r!("\\ce{(...)}", "*" => ["ce"]),
    r!("\\pu{(...)}", "*" => ["write": "{", "pu", "write": "}"]),
    r!("\\,|\\x{}{}|\\x{}|\\x", "*" => ["copy"]),
    r!("else2", "*" => ["copy"]),
]);

machine!(BD => [
    r!("empty", "*" => []),
    r!("x$", "0" => [] -> "!f", rev = true),
    r!("formula$", "0" => [] -> "f", rev = true),
    r!("else", "0" => [] -> "!f", rev = true),
    r!("-9.,9 no missing 0", "*" => ["9,9"]),
    r!(".", "*" => ["insert": "electron dot"]),
    r!("a-z", "f" => ["tex-math"]),
    r!("x", "*" => ["insert": "KV x"]),
    r!("letters", "*" => ["rm"]),
    r!("'", "*" => ["insert": "prime"]),
    r!("${(...)}$__$(...)$", "*" => ["tex-math"]),
    r!("{(...)}", "*" => ["text"]),
    r!("\\color{(...)}{(...)}", "*" => ["color-output"]),
    r!("\\color{(...)}", "*" => ["color0-output"]),
    r!("\\ce{(...)}", "*" => ["ce"]),
    r!("\\pu{(...)}", "*" => ["write": "{", "pu", "write": "}"]),
    r!("\\,|\\x{}{}|\\x{}|\\x", "*" => ["copy"]),
    r!("else2", "*" => ["copy"]),
]);

machine!(OXIDATION => [
    r!("empty", "*" => ["roman-numeral"]),
    r!("pm-operator", "*" => ["o=+p1": "\\pm"]),
    r!("else", "*" => ["o="]),
]);

machine!(TEX_MATH => [
    r!("empty", "*" => ["output"]),
    r!("\\ce{(...)}", "*" => ["output", "ce"]),
    r!("\\pu{(...)}", "*" => ["output", "write": "{", "pu", "write": "}"]),
    r!("{...}|\\,|\\x{}{}|\\x{}|\\x", "*" => ["o="]),
    r!("else", "*" => ["o="]),
]);

machine!(TEX_MATH_TIGHT => [
    r!("empty", "*" => ["output"]),
    r!("\\ce{(...)}", "*" => ["output", "ce"]),
    r!("\\pu{(...)}", "*" => ["output", "write": "{", "pu", "write": "}"]),
    r!("{...}|\\,|\\x{}{}|\\x{}|\\x", "*" => ["o="]),
    r!("-|+", "*" => ["tight operator"]),
    r!("else", "*" => ["o="]),
]);

machine!(NUM99 => [
    r!("empty", "*" => []),
    r!(",", "*" => ["comma"]),
    r!("else", "*" => ["copy"]),
]);

machine!(PU => [
    r!("empty", "*" => ["output"]),
    r!("space$", "*" => ["output", "space"]),
    r!("{[(|)]}", "0|a" => ["copy"]),
    r!("(-)(9)^(-9)", "0" => ["number^"] -> "a"),
    r!("(-)(9.,9)(e)(99)", "0" => ["enumber"] -> "a"),
    r!("space", "0|a" => []),
    r!("pm-operator", "0|a" => ["operator": "\\pm"] -> "0"),
    r!("operator", "0|a" => ["copy"] -> "0"),
    r!("//", "d" => ["o="] -> "/"),
    r!("/", "d" => ["o="] -> "/"),
    r!("{...}|else", "0|d" => ["d="] -> "d"),
    r!("{...}|else", "a" => ["space", "d="] -> "d"),
    r!("{...}|else", "/|q" => ["q="] -> "q"),
]);

machine!(PU2 => [
    r!("empty", "*" => ["output"]),
    r!("*", "*" => ["output", "cdot"] -> "0"),
    r!("\\x", "*" => ["rm="]),
    r!("space", "*" => ["output", "space"] -> "0"),
    r!("^{(...)}|^(-1)", "1" => ["^(-1)"]),
    r!("-9.,9", "0" => ["rm="] -> "0"),
    r!("-9.,9", "1" => ["^(-1)"] -> "0"),
    r!("{...}|else", "*" => ["rm="] -> "1"),
]);

machine!(PU99 => [
    r!("empty", "0" => ["output-0"]),
    r!("empty", "o" => ["output-o"]),
    r!(",", "0" => ["output-0", "comma"] -> "o"),
    r!(".", "0" => ["output-0", "copy"] -> "o"),
    r!("else", "*" => ["text="]),
]);

// =========================================================================
// 机器局部动作分发
// =========================================================================

fn machine_action(
    machine: &str,
    buf: &mut Buffer,
    m: &MVal,
    opt: &Option<String>,
    type_: &str,
) -> Option<Out> {
    match machine {
        "ce" => ce_action(buf, m, opt, type_),
        "text" => text_action(buf, type_),
        "pq" => pq_action(buf, m, type_),
        "bd" => bd_action(buf, m, type_),
        "oxidation" => oxidation_action(buf, type_),
        "tex-math" | "tex-math tight" => texmath_action(machine, buf, m, type_),
        "9,9" => num99_action(type_),
        "pu" => pu_action(buf, m, opt, type_),
        "pu-2" => pu2_action(buf, m, type_),
        "pu-9,9" => pu99_action(buf, type_),
        _ => None,
    }
}

fn gof(opt_str: &Option<String>, m: &str) -> Field {
    Field::Nodes(go(opt_str.as_deref().unwrap_or(""), m))
}

fn arrow_sub(buf_field: &Option<String>, rdt: &Option<String>, ce_m: &str) -> Field {
    match rdt.as_deref() {
        Some("M") => Field::Nodes(go(buf_field.as_deref().unwrap_or(""), "tex-math")),
        Some("T") => Field::Nodes(vec![node_p1("text", Field::Str(buf_field.clone().unwrap_or_default()))]),
        _ => Field::Nodes(go(buf_field.as_deref().unwrap_or(""), ce_m)),
    }
}

fn ce_action(buf: &mut Buffer, m: &MVal, opt: &Option<String>, type_: &str) -> Option<Out> {
    let out = match type_ {
        "o after d" => {
            let mut ret: Vec<Parsed> = Vec::new();
            let d_is_int = buf
                .d
                .as_ref()
                .map(|d| re!("^[1-9][0-9]*$").is_match(d))
                .unwrap_or(false);
            if d_is_int {
                let tmp = buf.d.take();
                concat(&mut ret, ce_action(buf, m, &None, "output").unwrap_or(Out::None));
                ret.push(node("tinySkip"));
                buf.b = tmp;
            } else {
                concat(&mut ret, ce_action(buf, m, &None, "output").unwrap_or(Out::None));
            }
            append_field(&mut buf.o, m);
            Out::Many(ret)
        }
        "d= kv" => {
            buf.d = Some(mval_str(m));
            buf.d_type = Some("kv".into());
            Out::None
        }
        "charge or bond" => {
            if buf.begins_with_bond {
                let mut ret: Vec<Parsed> = Vec::new();
                concat(&mut ret, ce_action(buf, m, &None, "output").unwrap_or(Out::None));
                ret.push(node_kind("bond", "-"));
                Out::Many(ret)
            } else {
                buf.d = Some(mval_str(m));
                Out::None
            }
        }
        "- after o/d" => {
            let is_after_d = opt.as_deref() == Some("true");
            let o_str = buf.o.clone().unwrap_or_default();
            let c1 = match_pattern("orbital", &o_str);
            let c2 = match_pattern("one lowercase greek letter $", &o_str);
            let c3 = match_pattern("one lowercase latin letter $", &o_str);
            let c4 = match_pattern("$one lowercase latin letter$ $", &o_str);
            let m_str = mval_str(m);
            let hyphen_follows = m_str == "-"
                && ((c1.as_ref().map(|x| x.remainder.is_empty()).unwrap_or(false))
                    || c2.is_some()
                    || c3.is_some()
                    || c4.is_some());
            if hyphen_follows
                && buf.a.is_none()
                && buf.b.is_none()
                && buf.p.is_none()
                && buf.d.is_none()
                && buf.q.is_none()
                && c1.is_none()
                && c3.is_some()
            {
                let ov = buf.o.take().unwrap_or_default();
                buf.o = Some(format!("${}$", ov));
            }
            let mut ret: Vec<Parsed> = Vec::new();
            if hyphen_follows {
                concat(&mut ret, ce_action(buf, m, &None, "output").unwrap_or(Out::None));
                ret.push(node("hyphen"));
            } else {
                let d_str = buf.d.clone().unwrap_or_default();
                let c1d = match_pattern("digits", &d_str);
                if is_after_d && c1d.as_ref().map(|x| x.remainder.is_empty()).unwrap_or(false) {
                    append_field(&mut buf.d, m);
                    concat(&mut ret, ce_action(buf, m, &None, "output").unwrap_or(Out::None));
                } else {
                    concat(&mut ret, ce_action(buf, m, &None, "output").unwrap_or(Out::None));
                    ret.push(node_kind("bond", "-"));
                }
            }
            Out::Many(ret)
        }
        "a to o" => {
            buf.o = buf.a.take();
            Out::None
        }
        "sb=true" => {
            buf.sb = true;
            Out::None
        }
        "sb=false" => {
            buf.sb = false;
            Out::None
        }
        "beginsWithBond=true" => {
            buf.begins_with_bond = true;
            Out::None
        }
        "beginsWithBond=false" => {
            buf.begins_with_bond = false;
            Out::None
        }
        "parenthesisLevel++" => {
            buf.parenthesis_level += 1;
            Out::None
        }
        "parenthesisLevel--" => {
            buf.parenthesis_level -= 1;
            Out::None
        }
        "state of aggregation" => Out::One(node_p1("state of aggregation", Field::Nodes(go(&mval_str(m), "o")))),
        "comma" => {
            let raw = mval_str(m);
            let a = raw.trim_end();
            let with_space = a != raw;
            let kind = if with_space && buf.parenthesis_level == 0 {
                "comma enumeration L"
            } else {
                "comma enumeration M"
            };
            Out::One(node_p1(kind, Field::Str(a.to_string())))
        }
        "output" => {
            let entity_follows = match opt.as_deref() {
                Some("1") => 1,
                Some("2") => 2,
                _ => 0,
            };
            let ret: Vec<Parsed> = if buf.r.is_none() {
                let mut ret = Vec::new();
                let empty = buf.a.is_none()
                    && buf.b.is_none()
                    && buf.p.is_none()
                    && buf.o.is_none()
                    && buf.q.is_none()
                    && buf.d.is_none()
                    && entity_follows == 0;
                if !empty {
                    if buf.sb {
                        ret.push(node("entitySkip"));
                    }
                    let o_none = buf.o.is_none();
                    let q_none = buf.q.is_none();
                    let d_none = buf.d.is_none();
                    let b_none = buf.b.is_none();
                    let p_none = buf.p.is_none();
                    if o_none && q_none && d_none && b_none && p_none && entity_follows != 2 {
                        buf.o = buf.a.take();
                    } else if o_none && q_none && d_none && (buf.b.is_some() || buf.p.is_some()) {
                        buf.o = buf.a.take();
                        buf.d = buf.b.take();
                        buf.q = buf.p.take();
                    } else if buf.o.is_some()
                        && buf.d_type.as_deref() == Some("kv")
                        && match_pattern("d-oxidation$", &buf.d.clone().unwrap_or_default()).is_some()
                    {
                        buf.d_type = Some("oxidation".into());
                    } else if buf.o.is_some() && buf.d_type.as_deref() == Some("kv") && buf.q.is_none() {
                        buf.d_type = None;
                    }
                    let d_machine = if buf.d_type.as_deref() == Some("oxidation") {
                        "oxidation"
                    } else {
                        "bd"
                    };
                    ret.push(Parsed::N(NodeData {
                        type_: "chemfive".into(),
                        a: Some(gof(&buf.a.clone(), "a")),
                        b: Some(gof(&buf.b.clone(), "bd")),
                        p: Some(gof(&buf.p.clone(), "pq")),
                        o: Some(gof(&buf.o.clone(), "o")),
                        q: Some(gof(&buf.q.clone(), "pq")),
                        d: Some(gof(&buf.d.clone(), d_machine)),
                        d_type: buf.d_type.clone(),
                        ..Default::default()
                    }));
                }
                ret
            } else {
                let rd = arrow_sub(&buf.rd.clone(), &buf.rdt.clone(), "ce");
                let rq = arrow_sub(&buf.rq.clone(), &buf.rqt.clone(), "ce");
                vec![Parsed::N(NodeData {
                    type_: "arrow".into(),
                    r: buf.r.clone(),
                    rd: Some(rd),
                    rq: Some(rq),
                    ..Default::default()
                })]
            };
            buf.clear(true);
            Out::Many(ret)
        }
        "oxidation-output" => {
            let mut ret: Vec<Parsed> = vec![Parsed::S("{".into())];
            ret.extend(go(&mval_str(m), "oxidation"));
            ret.push(Parsed::S("}".into()));
            Out::Many(ret)
        }
        "frac-output" | "overset-output" | "underset-output" | "underbrace-output" => {
            let (node_type, p1m, p2m) = match type_ {
                "frac-output" => ("frac-ce", 0usize, 1usize),
                "overset-output" => ("overset", 0, 1),
                "underset-output" => ("underset", 0, 1),
                _ => ("underbrace", 0, 1),
            };
            let (g1, g2) = mval_pair(m, p1m, p2m);
            Out::One(node_p2(
                node_type,
                Field::Nodes(go(&g1, "ce")),
                Field::Nodes(go(&g2, "ce")),
            ))
        }
        "color-output" => {
            let (g1, g2) = mval_pair(m, 0, 1);
            Out::One(Parsed::N(NodeData {
                type_: "color".into(),
                color1: Some(g1),
                color2: Some(Field::Nodes(go(&g2, "ce"))),
                ..Default::default()
            }))
        }
        "r=" => {
            buf.r = Some(mval_str(m));
            Out::None
        }
        "rdt=" => {
            buf.rdt = Some(mval_str(m));
            Out::None
        }
        "rd=" => {
            buf.rd = Some(mval_str(m));
            Out::None
        }
        "rqt=" => {
            buf.rqt = Some(mval_str(m));
            Out::None
        }
        "rq=" => {
            buf.rq = Some(mval_str(m));
            Out::None
        }
        "operator" => Out::One(Parsed::N(NodeData {
            type_: "operator".into(),
            kind_: Some(opt.clone().unwrap_or_else(|| mval_str(m))),
            ..Default::default()
        })),
        _ => return None,
    };
    Some(out)
}

fn mval_pair(m: &MVal, i: usize, j: usize) -> (String, String) {
    match m {
        MVal::V(v) => (
            v.get(i).cloned().unwrap_or_default(),
            v.get(j).cloned().unwrap_or_default(),
        ),
        MVal::S(s) => (s.clone(), String::new()),
    }
}

fn text_action(buf: &mut Buffer, type_: &str) -> Option<Out> {
    if type_ == "output" {
        let ret = buf.text_.take().map(|t| {
            Out::One(node_p1("text", Field::Str(t)))
        });
        buf.clear(false);
        Some(ret.unwrap_or(Out::None))
    } else {
        None
    }
}

fn pq_action(_buf: &mut Buffer, m: &MVal, type_: &str) -> Option<Out> {
    match type_ {
        "state of aggregation" => Some(Out::One(node_p1("state of aggregation subscript", Field::Nodes(go(&mval_str(m), "o"))))),
        "color-output" => {
            let (g1, g2) = mval_pair(m, 0, 1);
            Some(Out::One(Parsed::N(NodeData {
                type_: "color".into(),
                color1: Some(g1),
                color2: Some(Field::Nodes(go(&g2, "pq"))),
                ..Default::default()
            })))
        }
        _ => None,
    }
}

fn bd_action(_buf: &mut Buffer, m: &MVal, type_: &str) -> Option<Out> {
    if type_ == "color-output" {
        let (g1, g2) = mval_pair(m, 0, 1);
        Some(Out::One(Parsed::N(NodeData {
            type_: "color".into(),
            color1: Some(g1),
            color2: Some(Field::Nodes(go(&g2, "bd"))),
            ..Default::default()
        })))
    } else {
        None
    }
}

fn oxidation_action(buf: &mut Buffer, type_: &str) -> Option<Out> {
    if type_ == "roman-numeral" {
        Some(Out::One(node_p1("roman numeral", Field::Str(buf.o.clone().unwrap_or_default()))))
    } else {
        None
    }
}

fn texmath_action(machine: &str, buf: &mut Buffer, m: &MVal, type_: &str) -> Option<Out> {
    match type_ {
        "tight operator" => {
            append_str(&mut buf.o, &format!("{{{}}}", mval_str(m)));
            Some(Out::None)
        }
        "output" => {
            let ret = buf.o.take().map(|o| {
                Out::One(node_p1("tex-math", Field::Str(o)))
            });
            buf.clear(false);
            let _ = machine;
            Some(ret.unwrap_or(Out::None))
        }
        _ => None,
    }
}

/// 只接管 `comma`；`copy` 等交给通用动作，否则数字会被吞掉（H2O 丢下标）。
fn num99_action(type_: &str) -> Option<Out> {
    (type_ == "comma").then(|| {
        Out::One(node("commaDecimal"))
    })
}

fn pu_action(buf: &mut Buffer, m: &MVal, opt: &Option<String>, type_: &str) -> Option<Out> {
    let out = match type_ {
        "enumber" => {
            let v = match m {
                MVal::V(v) => v.clone(),
                MVal::S(s) => vec![s.clone()],
            };
            let mut ret: Vec<Parsed> = Vec::new();
            let g0 = v.first().map(|s| s.as_str()).unwrap_or("");
            if g0 == "+-" || g0 == "+/-" {
                ret.push(Parsed::S("\\pm ".into()));
            } else if !g0.is_empty() {
                ret.push(Parsed::S(g0.to_string()));
            }
            let g1 = v.get(1).cloned().unwrap_or_default();
            if !g1.is_empty() {
                ret.extend(go(&g1, "pu-9,9"));
                let g2 = v.get(2).cloned().unwrap_or_default();
                if !g2.is_empty() {
                    if g2.contains(',') || g2.contains('.') {
                        ret.extend(go(&g2, "pu-9,9"));
                    } else {
                        ret.push(Parsed::S(g2));
                    }
                }
                let g3 = v.get(3).map(|s| s.as_str()).unwrap_or("");
                let g4 = v.get(4).map(|s| s.as_str()).unwrap_or("");
                if !g3.is_empty() || !g4.is_empty() {
                    if g3 == "e" || g4 == "*" {
                        ret.push(node("cdot"));
                    } else {
                        ret.push(node("times"));
                    }
                }
            }
            let g5 = v.get(5).cloned().unwrap_or_default();
            if !g5.is_empty() {
                ret.push(Parsed::S(format!("10^{{{}}}", g5)));
            }
            Out::Many(ret)
        }
        "number^" => {
            let v = match m {
                MVal::V(v) => v.clone(),
                MVal::S(s) => vec![s.clone()],
            };
            let mut ret: Vec<Parsed> = Vec::new();
            let g0 = v.first().map(|s| s.as_str()).unwrap_or("");
            if g0 == "+-" || g0 == "+/-" {
                ret.push(Parsed::S("\\pm ".into()));
            } else if !g0.is_empty() {
                ret.push(Parsed::S(g0.to_string()));
            }
            let g1 = v.get(1).cloned().unwrap_or_default();
            ret.extend(go(&g1, "pu-9,9"));
            let g2 = v.get(2).cloned().unwrap_or_default();
            ret.push(Parsed::S(format!("^{{{}}}", g2)));
            Out::Many(ret)
        }
        "operator" => Out::One(Parsed::N(NodeData {
            type_: "operator".into(),
            kind_: Some(opt.clone().unwrap_or_else(|| mval_str(m))),
            ..Default::default()
        })),
        "space" => Out::One(node("pu-space-1")),
        "output" => {
            // {(...)} 解包
            if let Some(d) = &buf.d {
                if let Some(md) = match_pattern("{(...)}", d) {
                    if md.remainder.is_empty() {
                        buf.d = Some(mval_str(&md.m));
                    }
                }
            }
            if let Some(q) = &buf.q {
                if let Some(mq) = match_pattern("{(...)}", q) {
                    if mq.remainder.is_empty() {
                        buf.q = Some(mval_str(&mq.m));
                    }
                }
            }
            fn rep_c_f(s: &str) -> String {
                s.replace("\u{00B0}C", "{}^{\\circ}C")
                    .replace("^oC", "{}^{\\circ}C")
                    .replace("^{o}C", "{}^{\\circ}C")
                    .replace("\u{00B0}F", "{}^{\\circ}F")
                    .replace("^oF", "{}^{\\circ}F")
                    .replace("^{o}F", "{}^{\\circ}F")
            }
            if let Some(d) = buf.d.as_mut() {
                *d = rep_c_f(d);
            }
            let ret: Vec<Parsed> = if let Some(q) = buf.q.as_mut() {
                *q = rep_c_f(q);
                let bd = go(&buf.d.clone().unwrap_or_default(), "pu");
                let bq = go(&buf.q.clone().unwrap_or_default(), "pu");
                if buf.o.as_deref() == Some("//") {
                    vec![node_p2("pu-frac", Field::Nodes(bd), Field::Nodes(bq))]
                } else {
                    let mut ret = bd;
                    if ret.len() > 1 || bq.len() > 1 {
                        ret.push(node(" / "));
                    } else {
                        ret.push(node("/"));
                    }
                    ret.extend(bq);
                    ret
                }
            } else {
                go(&buf.d.clone().unwrap_or_default(), "pu-2")
            };
            buf.clear(false);
            Out::Many(ret)
        }
        _ => return None,
    };
    Some(out)
}

fn pu2_action(buf: &mut Buffer, m: &MVal, type_: &str) -> Option<Out> {
    let out = match type_ {
        "cdot" => Out::One(node("tight cdot")),
        "^(-1)" => {
            if let Some(rm) = buf.rm.as_mut() {
                rm.push_str(&format!("^{{{}}}", mval_str(m)));
            }
            Out::None
        }
        "space" => Out::One(node("pu-space-2")),
        "output" => {
            let ret: Vec<Parsed> = if let Some(rm) = &buf.rm {
                if let Some(mrm) = match_pattern("{(...)}", rm) {
                    if mrm.remainder.is_empty() {
                        go(&mval_str(&mrm.m), "pu")
                    } else {
                        vec![node_p1("rm", Field::Str(rm.clone()))]
                    }
                } else {
                    vec![node_p1("rm", Field::Str(rm.clone()))]
                }
            } else {
                Vec::new()
            };
            buf.clear(false);
            Out::Many(ret)
        }
        _ => return None,
    };
    Some(out)
}

fn pu99_action(buf: &mut Buffer, type_: &str) -> Option<Out> {
    let out = match type_ {
        "comma" => Out::One(node("commaDecimal")),
        "output-0" => {
            let text = buf.text_.clone().unwrap_or_default();
            let ret = thousands_split(&text, true);
            buf.clear(false);
            Out::Many(ret)
        }
        "output-o" => {
            let text = buf.text_.clone().unwrap_or_default();
            let ret = thousands_split(&text, false);
            buf.clear(false);
            Out::Many(ret)
        }
        _ => return None,
    };
    Some(out)
}

/// 千分位拆分（pu-9,9 的 output-0 / output-o）。
fn thousands_split(text: &str, reverse: bool) -> Vec<Parsed> {
    let mut ret: Vec<Parsed> = Vec::new();
    if text.len() > 4 {
        if reverse {
            let mut a = text.len() % 3;
            if a == 0 {
                a = 3;
            }
            let mut i = text.len().saturating_sub(3);
            while i > 0 {
                ret.push(Parsed::S(text[i..i + 3].to_string()));
                ret.push(node("1000 separator"));
                i = i.saturating_sub(3);
            }
            ret.push(Parsed::S(text[..a].to_string()));
            ret.reverse();
        } else {
            let a = text.len() - 3;
            let mut i = 0;
            while i < a {
                ret.push(Parsed::S(text[i..i + 3].to_string()));
                ret.push(node("1000 separator"));
                i += 3;
            }
            ret.push(Parsed::S(text[i..].to_string()));
        }
    } else {
        ret.push(Parsed::S(text.to_string()));
    }
    ret
}
