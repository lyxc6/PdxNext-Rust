//! Paradox-script condition parsing and three-valued evaluation.
//!
//! Shared by achievements (start/completion conditions) and saves (mod and
//! version differences). The engine never guesses: a trigger it cannot
//! resolve is [`Tristate::Unknown`], and an unknown is never treated as a
//! failure or as reachable.
//!
//! Interface for the achievement, save and store lines:
//! - [`parse_script`] turns a `key = { ... }` document into [`Node`]s.
//! - [`ConditionContext`] supplies read-only facts (save snapshot values,
//!   installed DLC, game rules and scripted triggers).
//! - [`Evaluator::evaluate`] returns a [`ConditionResult`] with the tri-state
//!   outcome and source evidence for every decisive branch.

use std::collections::HashSet;

/// Maximum nesting before evaluation is reported as unknown.
pub const MAX_DEPTH: usize = 64;

/// Three-valued logic: an unknown is never coerced to true or false.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tristate {
    Satisfied,
    Unsatisfied,
    Unknown,
}

impl Tristate {
    /// Definite false wins, then unknown, then true.
    pub fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unsatisfied, _) | (_, Self::Unsatisfied) => Self::Unsatisfied,
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            _ => Self::Satisfied,
        }
    }

    /// Definite true wins, then unknown, then false.
    pub fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Satisfied, _) | (_, Self::Satisfied) => Self::Satisfied,
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            _ => Self::Unsatisfied,
        }
    }

    pub fn not(self) -> Self {
        match self {
            Self::Satisfied => Self::Unsatisfied,
            Self::Unsatisfied => Self::Satisfied,
            Self::Unknown => Self::Unknown,
        }
    }
}

/// One script node: a bare atom or `key [op] values`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Atom(String),
    Key {
        name: String,
        operator: Option<String>,
        values: Vec<Node>,
        line: u32,
    },
}

impl Node {
    pub fn line(&self) -> u32 {
        match self {
            Self::Atom(_) => 0,
            Self::Key { line, .. } => *line,
        }
    }
}

/// Parse a Paradox script document.
pub fn parse_script(text: &str) -> Result<Vec<Node>, String> {
    let tokens = tokenize(text)?;
    let mut parser = Parser { tokens, index: 0 };
    let mut nodes = Vec::new();
    while parser.index < parser.tokens.len() {
        nodes.push(parser.node()?);
    }
    Ok(nodes)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Token {
    text: String,
    line: u32,
    symbol: bool,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut line = 1u32;
    let mut in_comment = false;
    let mut quote: Option<char> = None;
    let flush = |current: &mut String, line: u32, tokens: &mut Vec<Token>| {
        if !current.is_empty() {
            tokens.push(Token {
                text: std::mem::take(current),
                line,
                symbol: false,
            });
        }
    };
    for character in text.chars() {
        if character == '\n' {
            line += 1;
            in_comment = false;
            continue;
        }
        if in_comment {
            continue;
        }
        if let Some(active) = quote {
            if character == active {
                quote = None;
            } else {
                current.push(character);
            }
            continue;
        }
        match character {
            '#' => {
                flush(&mut current, line, &mut tokens);
                in_comment = true;
            }
            '"' | '\'' => {
                flush(&mut current, line, &mut tokens);
                quote = Some(character);
            }
            '{' | '}' | '=' => {
                flush(&mut current, line, &mut tokens);
                tokens.push(Token {
                    text: character.to_string(),
                    line,
                    symbol: true,
                });
            }
            '<' | '>' | '!' => {
                flush(&mut current, line, &mut tokens);
                tokens.push(Token {
                    text: character.to_string(),
                    line,
                    symbol: true,
                });
            }
            c if c.is_whitespace() => flush(&mut current, line, &mut tokens),
            c => current.push(c),
        }
    }
    if quote.is_some() {
        return Err(format!("unterminated string at line {line}"));
    }
    flush(&mut current, line, &mut tokens);
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.index)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.index).cloned();
        if token.is_some() {
            self.index += 1;
        }
        token
    }

    fn node(&mut self) -> Result<Node, String> {
        let token = self
            .next()
            .ok_or_else(|| "unexpected end of script".to_string())?;
        if token.text == "}" {
            return Err(format!("unexpected }} at line {}", token.line));
        }
        let Some(next) = self.peek().cloned() else {
            return Ok(Node::Atom(token.text));
        };
        let operator = if next.symbol && matches!(next.text.as_str(), "=" | "<" | ">" | "!") {
            let mut op = self.next().unwrap().text;
            if op != "=" && self.peek().is_some_and(|t| t.text == "=") {
                self.next();
                op.push('=');
            }
            Some(op)
        } else {
            None
        };
        let Some(next) = self.peek().cloned() else {
            return Ok(Node::Atom(token.text));
        };
        if operator.is_none() && next.text == "{" {
            self.next();
            let values = self.block()?;
            return Ok(Node::Key {
                name: token.text,
                operator: None,
                values,
                line: token.line,
            });
        }
        if operator.is_none() {
            return Ok(Node::Atom(token.text));
        }
        let values = if next.text == "{" {
            self.next();
            self.block()?
        } else {
            let value = self.node()?;
            vec![value]
        };
        Ok(Node::Key {
            name: token.text,
            operator,
            values,
            line: token.line,
        })
    }

    fn block(&mut self) -> Result<Vec<Node>, String> {
        let mut nodes = Vec::new();
        loop {
            match self.peek() {
                None => return Err("unclosed block".to_string()),
                Some(token) if token.text == "}" => {
                    self.next();
                    return Ok(nodes);
                }
                Some(_) => nodes.push(self.node()?),
            }
        }
    }
}

/// Source location for one decisive evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub key: String,
    pub line: u32,
    pub detail: String,
}

/// Evaluation result. `analyzed` is false when the script could not be
/// understood at all (parse failure or depth limit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConditionResult {
    pub outcome: Tristate,
    pub analyzed: bool,
    pub evidence: Vec<Evidence>,
}

impl ConditionResult {
    fn new(outcome: Tristate, evidence: Vec<Evidence>) -> Self {
        Self {
            outcome,
            analyzed: true,
            evidence,
        }
    }

    fn unknown(key: &str, line: u32, detail: impl Into<String>) -> Self {
        Self::new(
            Tristate::Unknown,
            vec![Evidence {
                key: key.to_string(),
                line,
                detail: detail.into(),
            }],
        )
    }
}

/// Read-only facts from a save snapshot, installation or rules file.
pub trait ConditionContext {
    /// Numeric or string value by key (`None` when not present).
    fn lookup(&self, key: &str) -> Option<String>;
    /// Whether a DLC is installed.
    fn has_dlc(&self, dlc: &str) -> bool;
    /// Game rule value by name.
    fn rule(&self, rule: &str) -> Option<String>;
    /// Body of a scripted trigger, for `key = { ... }` indirection.
    fn scripted_trigger(&self, name: &str) -> Option<Vec<Node>>;
}

/// Stateless evaluator with a recursion guard.
#[derive(Clone, Debug)]
pub struct Evaluator {
    max_depth: usize,
}

impl Default for Evaluator {
    fn default() -> Self {
        Self {
            max_depth: MAX_DEPTH,
        }
    }
}

impl Evaluator {
    pub fn with_max_depth(max_depth: usize) -> Self {
        Self { max_depth }
    }

    /// Evaluate a condition list as an implicit AND.
    pub fn evaluate(&self, nodes: &[Node], context: &dyn ConditionContext) -> ConditionResult {
        let mut visited = HashSet::new();
        self.evaluate_all(nodes, context, &mut visited, 0)
    }

    fn evaluate_all(
        &self,
        nodes: &[Node],
        context: &dyn ConditionContext,
        visited: &mut HashSet<String>,
        depth: usize,
    ) -> ConditionResult {
        if depth > self.max_depth {
            return ConditionResult::unknown("<depth>", 0, "条件嵌套超过上限");
        }
        let mut outcome = Tristate::Satisfied;
        let mut evidence = Vec::new();
        for node in nodes {
            let result = self.evaluate_node(node, context, visited, depth);
            evidence.extend(result.evidence);
            outcome = outcome.and(result.outcome);
            if outcome == Tristate::Unsatisfied {
                break;
            }
        }
        ConditionResult::new(outcome, evidence)
    }

    fn evaluate_node(
        &self,
        node: &Node,
        context: &dyn ConditionContext,
        visited: &mut HashSet<String>,
        depth: usize,
    ) -> ConditionResult {
        let Node::Key {
            name,
            operator,
            values,
            line,
        } = node
        else {
            return ConditionResult::unknown("<atom>", 0, "孤立值无法求值");
        };
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "and" | "all" | "trigger" => self.evaluate_all(values, context, visited, depth + 1),
            "or" | "any" => {
                let mut outcome = Tristate::Unsatisfied;
                let mut evidence = Vec::new();
                for value in values {
                    let result = self.evaluate_node(value, context, visited, depth + 1);
                    evidence.extend(result.evidence);
                    outcome = outcome.or(result.outcome);
                    if outcome == Tristate::Satisfied {
                        break;
                    }
                }
                ConditionResult::new(outcome, evidence)
            }
            "not" | "none" => {
                let result = self.evaluate_all(values, context, visited, depth + 1);
                let mut result = result;
                result.outcome = result.outcome.not();
                result
            }
            "has_dlc" | "has_dlc_feature" => {
                let Some(Node::Atom(dlc)) = values.first() else {
                    return ConditionResult::unknown(name, *line, "has_dlc 缺少参数");
                };
                let outcome = if context.has_dlc(dlc) {
                    Tristate::Satisfied
                } else {
                    Tristate::Unsatisfied
                };
                ConditionResult::new(
                    outcome,
                    vec![Evidence {
                        key: name.clone(),
                        line: *line,
                        detail: dlc.clone(),
                    }],
                )
            }
            "has_game_rule" | "game_rules" | "has_rule" => {
                let Some(Node::Key {
                    name: rule,
                    values,
                    ..
                }) = values.first()
                else {
                    return ConditionResult::unknown(name, *line, "缺少规则名");
                };
                let expected = values.first().and_then(atom_text);
                match (context.rule(rule), expected) {
                    (Some(actual), Some(expected)) if actual == expected => {
                        ConditionResult::new(Tristate::Satisfied, Vec::new())
                    }
                    (Some(_), Some(_)) => ConditionResult::new(Tristate::Unsatisfied, Vec::new()),
                    _ => ConditionResult::unknown(name, *line, format!("规则 {rule} 未知")),
                }
            }
            _ => {
                if let Some(scripted) = context.scripted_trigger(name) {
                    if !visited.insert(name.clone()) {
                        return ConditionResult::unknown(name, *line, "脚本触发器递归");
                    }
                    let result = self.evaluate_all(&scripted, context, visited, depth + 1);
                    visited.remove(name);
                    return result;
                }
                match (context.lookup(name), operator.as_deref(), values.first().and_then(atom_text)) {
                    (Some(actual), Some(op), Some(expected)) => {
                        let outcome = compare(&actual, op, &expected);
                        ConditionResult::new(
                            outcome,
                            vec![Evidence {
                                key: name.clone(),
                                line: *line,
                                detail: format!("{actual} {op} {expected}"),
                            }],
                        )
                    }
                    _ => ConditionResult::unknown(name, *line, "没有可用的存档或规则值"),
                }
            }
        }
    }
}

fn atom_text(node: &Node) -> Option<String> {
    match node {
        Node::Atom(text) => Some(text.clone()),
        Node::Key { values, .. } => values.first().and_then(atom_text),
    }
}

fn compare(actual: &str, operator: &str, expected: &str) -> Tristate {
    let numeric = |text: &str| text.parse::<f64>().ok();
    let ordering = match (numeric(actual), numeric(expected)) {
        (Some(left), Some(right)) => left.partial_cmp(&right),
        _ => Some(actual.cmp(expected)),
    };
    let Some(ordering) = ordering else {
        return Tristate::Unknown;
    };
    let satisfied = match operator {
        "=" | "==" => ordering == std::cmp::Ordering::Equal,
        "!=" | "!" => ordering != std::cmp::Ordering::Equal,
        ">" => ordering == std::cmp::Ordering::Greater,
        "<" => ordering == std::cmp::Ordering::Less,
        ">=" => ordering != std::cmp::Ordering::Less,
        "<=" => ordering != std::cmp::Ordering::Greater,
        _ => return Tristate::Unknown,
    };
    if satisfied {
        Tristate::Satisfied
    } else {
        Tristate::Unsatisfied
    }
}

/// Chinese, human-readable summary of a condition tree.
///
/// The detail UI shows this line and keeps the original script in a collapsed
/// section. Anything the engine cannot decide is labelled 无法判断 with its
/// source line; nothing is guessed.
pub fn describe(nodes: &[Node]) -> String {
    describe_all(nodes, 0)
}

fn describe_all(nodes: &[Node], depth: usize) -> String {
    if depth > 8 {
        return "条件过深（原文已折叠）".to_string();
    }
    let parts: Vec<String> = nodes.iter().map(|node| describe_node(node, depth)).collect();
    if parts.is_empty() {
        "无额外条件".to_string()
    } else {
        parts.join("；")
    }
}

fn describe_node(node: &Node, depth: usize) -> String {
    let Node::Key {
        name,
        operator,
        values,
        line,
    } = node
    else {
        return match node {
            Node::Atom(value) => format!("值「{value}」"),
            Node::Key { .. } => unreachable!(),
        };
    };
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "and" | "all" | "trigger" => format!("全部满足（{}）", describe_all(values, depth + 1)),
        "or" | "any" => format!("任一满足（{}）", describe_all(values, depth + 1)),
        "not" | "none" => format!("不满足（{}）", describe_all(values, depth + 1)),
        "has_dlc" | "has_dlc_feature" => match values.first().and_then(atom_text) {
            Some(dlc) => format!("已安装 DLC「{dlc}」"),
            None => format!("无法判断：{name} 缺少参数（第 {line} 行）"),
        },
        "has_game_rule" | "game_rules" | "has_rule" => match values.first() {
            Some(Node::Key {
                name: rule,
                values,
                ..
            }) => match values.first().and_then(atom_text) {
                Some(value) => format!("游戏规则「{rule}」为「{value}」"),
                None => format!("游戏规则「{rule}」（值未知）"),
            },
            _ => format!("无法判断：{name} 缺少规则名（第 {line} 行）"),
        },
        _ => match (operator.as_deref(), values.first()) {
            (Some(op), Some(Node::Atom(value))) => {
                let symbol = match op {
                    "=" | "==" => "等于",
                    "!=" | "!" => "不等于",
                    ">" => "大于",
                    "<" => "小于",
                    ">=" => "大于等于",
                    "<=" => "小于等于",
                    other => other,
                };
                // Units are unknown: keep the raw value, never invent one.
                format!("「{name}」{symbol}「{value}」（原始值）")
            }
            _ => format!("无法判断：「{name}」（第 {line} 行，原文见折叠）"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Facts {
        values: HashMap<String, String>,
        dlcs: HashSet<String>,
        rules: HashMap<String, String>,
        triggers: HashMap<String, Vec<Node>>,
    }

    impl ConditionContext for Facts {
        fn lookup(&self, key: &str) -> Option<String> {
            self.values.get(key).cloned()
        }
        fn has_dlc(&self, dlc: &str) -> bool {
            self.dlcs.contains(dlc)
        }
        fn rule(&self, rule: &str) -> Option<String> {
            self.rules.get(rule).cloned()
        }
        fn scripted_trigger(&self, name: &str) -> Option<Vec<Node>> {
            self.triggers.get(name).cloned()
        }
    }

    #[test]
    fn parses_nested_blocks_comments_and_operators() {
        let nodes = parse_script(
            "# comment\nand = {\n  gold >= 100\n  has_dlc = \"royal_court\"\n  or = { a = 1 b = 2 }\n}",
        )
        .unwrap();
        assert_eq!(nodes.len(), 1);
        let Node::Key { name, values, .. } = &nodes[0] else {
            panic!("expected block");
        };
        assert_eq!(name, "and");
        assert_eq!(values.len(), 3);
        let Node::Key { operator, .. } = &values[0] else {
            panic!("expected comparison");
        };
        assert_eq!(operator.as_deref(), Some(">="));
    }

    #[test]
    fn unknown_is_never_satisfied_or_unsatisfied() {
        let facts = Facts::default();
        let nodes = parse_script("some_unknown_trigger = yes").unwrap();
        let result = Evaluator::default().evaluate(&nodes, &facts);
        assert_eq!(result.outcome, Tristate::Unknown);
        assert!(result.analyzed);
    }

    #[test]
    fn and_or_not_follow_three_valued_logic() {
        let mut facts = Facts::default();
        facts.dlcs.insert("installed".to_string());
        let evaluator = Evaluator::default();
        let satisfied = evaluator.evaluate(
            &parse_script("and = { has_dlc = installed mystery = 1 }").unwrap(),
            &facts,
        );
        assert_eq!(satisfied.outcome, Tristate::Unknown);
        let unsatisfied = evaluator.evaluate(
            &parse_script("and = { has_dlc = missing mystery = 1 }").unwrap(),
            &facts,
        );
        assert_eq!(unsatisfied.outcome, Tristate::Unsatisfied);
        let either = evaluator.evaluate(
            &parse_script("or = { has_dlc = installed mystery = 1 }").unwrap(),
            &facts,
        );
        assert_eq!(either.outcome, Tristate::Satisfied);
        let negated = evaluator.evaluate(
            &parse_script("not = { has_dlc = missing }").unwrap(),
            &facts,
        );
        assert_eq!(negated.outcome, Tristate::Satisfied);
    }

    #[test]
    fn compares_snapshot_values_numerically_and_as_text() {
        let mut facts = Facts::default();
        facts.values.insert("gold".to_string(), "150".to_string());
        facts.values.insert("tier".to_string(), "kingdom".to_string());
        let evaluator = Evaluator::default();
        assert_eq!(
            evaluator
                .evaluate(&parse_script("gold >= 100").unwrap(), &facts)
                .outcome,
            Tristate::Satisfied
        );
        assert_eq!(
            evaluator
                .evaluate(&parse_script("gold < 100").unwrap(), &facts)
                .outcome,
            Tristate::Unsatisfied
        );
        assert_eq!(
            evaluator
                .evaluate(&parse_script("tier = kingdom").unwrap(), &facts)
                .outcome,
            Tristate::Satisfied
        );
        assert_eq!(
            evaluator
                .evaluate(&parse_script("tier = empire").unwrap(), &facts)
                .outcome,
            Tristate::Unsatisfied
        );
    }

    #[test]
    fn scripted_trigger_cycles_are_unknown() {
        let mut facts = Facts::default();
        facts.triggers.insert(
            "loop_a".to_string(),
            parse_script("loop_b = yes").unwrap(),
        );
        facts.triggers.insert(
            "loop_b".to_string(),
            parse_script("loop_a = yes").unwrap(),
        );
        let result = Evaluator::default().evaluate(&parse_script("loop_a = yes").unwrap(), &facts);
        assert_eq!(result.outcome, Tristate::Unknown);
        assert!(result.evidence.iter().any(|item| item.detail.contains("递归")));
    }

    #[test]
    fn depth_limit_reports_unknown() {
        let mut text = String::new();
        for _ in 0..8 {
            text.push_str("and = { ");
        }
        text.push_str("has_dlc = x ");
        for _ in 0..8 {
            text.push_str("} ");
        }
        let nodes = parse_script(&text).unwrap();
        let result = Evaluator::with_max_depth(3).evaluate(&nodes, &Facts::default());
        assert_eq!(result.outcome, Tristate::Unknown);
    }

    #[test]
    fn chinese_summary_is_semantic_and_never_guesses() {
        let text = "and = { or = { has_dlc = royal gold >= 100 } not = { tier = kingdom } mystery_trigger = { foo = 1 } }";
        let summary = describe(&parse_script(text).unwrap());
        assert!(summary.contains("全部满足"), "{summary}");
        assert!(summary.contains("任一满足"), "{summary}");
        assert!(summary.contains("已安装 DLC「royal」"), "{summary}");
        assert!(summary.contains("大于等于"), "{summary}");
        assert!(summary.contains("不满足"), "{summary}");
        assert!(summary.contains("无法判断"), "{summary}");
        assert!(summary.contains("原始值"), "{summary}");
    }
}
