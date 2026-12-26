use crate::InputSignalsInfo;

pub(super) fn format_input_mapping_names(inputs_info: &InputSignalsInfo) -> String {
    let mut names: Vec<&str> = inputs_info.keys().map(String::as_str).collect();
    names.sort_unstable();
    if names.is_empty() {
        "(none)".to_string()
    } else {
        format_names_capped(&names)
    }
}

/// Maximum number of input names listed in a single error message.
pub(crate) const MAX_LISTED_INPUT_NAMES: usize = 20;

/// Join names with ", ", listing at most MAX_LISTED_INPUT_NAMES of them and
/// summarizing the rest as "... and K more". Real circuits can have thousands
/// of inputs, so the lists in error messages must stay bounded.
pub(crate) fn format_names_capped<S: AsRef<str>>(names: &[S]) -> String {
    let listed: Vec<&str> = names
        .iter()
        .take(MAX_LISTED_INPUT_NAMES)
        .map(AsRef::as_ref)
        .collect();
    let mut out = listed.join(", ");
    if names.len() > MAX_LISTED_INPUT_NAMES {
        out.push_str(&format!(
            ", ... and {} more",
            names.len() - MAX_LISTED_INPUT_NAMES
        ));
    }
    out
}

pub(super) fn missing_input_mapping_names(
    inputs_info: &InputSignalsInfo,
    inputs_set: &[bool],
) -> Vec<String> {
    let mut names: Vec<String> = inputs_info
        .iter()
        .filter_map(|(name, &(offset, len))| {
            let is_missing =
                (offset..offset + len).any(|idx| !inputs_set.get(idx).copied().unwrap_or(false));
            is_missing.then(|| name.clone())
        })
        .collect();
    names.sort_unstable();
    names
}

pub(super) fn format_missing_input_mapping_message(names: &[String]) -> String {
    if names.len() == 1 {
        format!("missing input signal {}", names[0])
    } else {
        format!("missing input signals {}", format_names_capped(names))
    }
}

pub(super) fn json_value_kind(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered_names(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("in{:03}", i)).collect()
    }

    #[test]
    fn format_names_capped_under_cap_lists_all_names() {
        assert_eq!(format_names_capped(&["a", "b", "c"]), "a, b, c");
        assert_eq!(format_names_capped(&["a"]), "a");
    }

    #[test]
    fn format_names_capped_at_cap_lists_all_names() {
        let names = numbered_names(MAX_LISTED_INPUT_NAMES);
        assert_eq!(format_names_capped(&names), names.join(", "));
    }

    #[test]
    fn format_names_capped_over_cap_reports_exact_remainder() {
        let names = numbered_names(MAX_LISTED_INPUT_NAMES + 1);
        assert_eq!(
            format_names_capped(&names),
            format!("{}, ... and 1 more", names[..MAX_LISTED_INPUT_NAMES].join(", "))
        );

        let names = numbered_names(MAX_LISTED_INPUT_NAMES + 2980);
        let formatted = format_names_capped(&names);
        assert!(formatted.ends_with("in019, ... and 2980 more"));
        assert!(!formatted.contains("in020"));
    }

    #[test]
    fn input_mapping_messages_cap_listed_names() {
        let names = numbered_names(MAX_LISTED_INPUT_NAMES + 5);

        let inputs_info: InputSignalsInfo = names
            .iter()
            .enumerate()
            .map(|(i, name)| (name.clone(), (i + 1, 1)))
            .collect();
        let formatted = format_input_mapping_names(&inputs_info);
        assert!(formatted.starts_with("in000, in001, "));
        assert!(formatted.ends_with("in019, ... and 5 more"));

        let message = format_missing_input_mapping_message(&names);
        assert!(message.starts_with("missing input signals in000, in001, "));
        assert!(message.ends_with("in019, ... and 5 more"));
    }
}
