//! `@rules` strings, parsed into rule specs that a [`DataSource`](crate::DataSource) validates with its framework.

/// What kind of value a rule applies to, which decides what `min`, `max`, `between` and `size` measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// Text: length.
    String,
    /// `Int` or `Float`: value.
    Number,
    /// A list: number of items.
    List,
    /// Anything else.
    Other,
}

/// One parsed rule, such as `max:255`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleSpec {
    /// The rule name, such as `max`.
    pub name: String,
    /// The parameters, split on commas (`regex` keeps its whole pattern).
    pub params: Vec<String>,
}

impl RuleSpec {
    /// Parse a Laravel rule string.
    ///
    /// # Errors
    ///
    /// When the rule is unknown or its parameters are missing.
    pub fn parse(rule: &str) -> Result<Self, String> {
        let (name, params) = match rule.split_once(':') {
            Some((name, params)) => (name.trim(), Some(params)),
            None => (rule.trim(), None),
        };

        let params = match (name, params) {
            (_, None) => Vec::new(),
            ("regex" | "not_regex", Some(pattern)) => vec![pattern.to_owned()],
            (_, Some(params)) => params.split(',').map(|param| param.trim().to_owned()).collect(),
        };

        let Some(arity) = arity(name) else {
            return Err(format!("The validation rule [{name}] is not supported."));
        };

        if params.len() < arity {
            return Err(format!("The validation rule [{name}] needs {arity} parameter(s)."));
        }

        Ok(Self {
            name: name.to_owned(),
            params,
        })
    }
}

/// The minimum number of parameters of a supported rule.
fn arity(name: &str) -> Option<usize> {
    Some(match name {
        "required" | "filled" | "present" | "missing" | "prohibited" | "accepted" | "declined" | "nullable"
        | "sometimes" | "bail" | "string" | "email" | "url" | "uuid" | "ulid" | "ip" | "ipv4" | "ipv6"
        | "mac_address" | "json" | "alpha" | "alpha_num" | "alpha_dash" | "ascii" | "lowercase" | "uppercase"
        | "confirmed" | "date" | "timezone" | "hex_color" | "base64" | "distinct" | "list" | "integer" | "numeric"
        | "boolean" | "array" | "file" | "image" => 0,
        "min"
        | "max"
        | "size"
        | "in"
        | "not_in"
        | "starts_with"
        | "ends_with"
        | "doesnt_start_with"
        | "doesnt_end_with"
        | "same"
        | "different"
        | "gt"
        | "gte"
        | "lt"
        | "lte"
        | "digits"
        | "min_digits"
        | "max_digits"
        | "decimal"
        | "multiple_of"
        | "date_format"
        | "after"
        | "after_or_equal"
        | "before"
        | "before_or_equal"
        | "date_equals"
        | "regex"
        | "not_regex"
        | "required_with"
        | "required_with_all"
        | "required_without"
        | "required_without_all"
        | "required_if_accepted"
        | "required_if_declined"
        | "prohibited_if_accepted"
        | "prohibited_if_declined"
        | "prohibits"
        | "present_with"
        | "present_with_all"
        | "missing_with"
        | "missing_with_all"
        | "unique"
        | "exists" => 1,
        "between" | "digits_between" | "required_if" | "required_unless" | "prohibited_if" | "prohibited_unless"
        | "accepted_if" | "declined_if" | "present_if" | "present_unless" | "missing_if" | "missing_unless" => 2,
        _ => return None,
    })
}

/// The rules of one argument or input field, at a concrete path such as `input.email` or `items.0.name`.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldRules {
    /// The dotted path in the field's arguments.
    pub path: String,
    /// The rules, in order.
    pub rules: Vec<RuleSpec>,
    /// A custom attribute name for messages.
    pub attribute: Option<String>,
    /// Custom messages: rule name to message.
    pub messages: Vec<(String, String)>,
    /// What the value is.
    pub kind: ValueKind,
}

#[cfg(test)]
mod tests {
    use super::RuleSpec;

    #[test]
    fn parses_rules() {
        assert_eq!(RuleSpec::parse("max:255").unwrap().params, ["255"]);
        assert_eq!(RuleSpec::parse("in:a, b").unwrap().params, ["a", "b"]);
        assert_eq!(RuleSpec::parse("regex:/^a,b$/").unwrap().params, ["/^a,b$/"]);
        assert!(RuleSpec::parse("required").unwrap().params.is_empty());
        assert!(RuleSpec::parse("max").is_err());
        assert!(RuleSpec::parse("no_such_rule").is_err());
    }
}
