//! Choices on the axes of the application, as `-u` and the wiring check write them.

use crate::axis::{Activation, AxisInfo, Choice};

use super::error::ChoiceError;

const CHOICE_SEPARATOR: char = ':';

/// Turns words written as `axis:choice` into choices of the given axes. The same choice twice is
/// one choice; two different choices of one axis are refused.
pub(crate) fn parse_choice_words<'a>(
    words: impl IntoIterator<Item = &'a str>,
    axes: &[AxisInfo],
) -> Result<Vec<Choice>, ChoiceError> {
    let mut out: Vec<Choice> = Vec::new();
    // every axis that was given a choice, in order, with the distinct choices it was given
    let mut chosen: Vec<(AxisInfo, Vec<String>)> = Vec::new();
    for word in words {
        let malformed = || ChoiceError::Malformed {
            text: word.to_string(),
        };
        let (axis_name, choice_name) = word.split_once(CHOICE_SEPARATOR).ok_or_else(malformed)?;
        if axis_name.is_empty() || choice_name.is_empty() {
            return Err(malformed());
        }
        let axis = axes.iter().find(|a| a.name() == axis_name).ok_or_else(|| {
            ChoiceError::UnknownAxis {
                axis: axis_name.to_string(),
                axes: axes.to_vec(),
            }
        })?;
        let choice = axis
            .choice(choice_name)
            .ok_or_else(|| ChoiceError::UnknownChoice {
                axis: *axis,
                choice: choice_name.to_string(),
            })?;
        let at = match chosen.iter().position(|(a, _)| a == axis) {
            Some(at) => at,
            None => {
                chosen.push((*axis, Vec::new()));
                chosen.len() - 1
            }
        };
        let names = &mut chosen[at].1;
        if !names.iter().any(|n| n == choice_name) {
            names.push(choice_name.to_string());
            out.push(choice);
        }
    }
    let conflicts: Vec<(AxisInfo, Vec<String>)> = chosen
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .collect();
    if conflicts.is_empty() {
        Ok(out)
    } else {
        Err(ChoiceError::Conflicting { conflicts })
    }
}

/// The axes on which the activation has no choice.
pub(crate) fn unset_axes(axes: &[AxisInfo], activation: &Activation) -> Vec<AxisInfo> {
    axes.iter()
        .filter(|a| activation.choice_of(a).is_none())
        .copied()
        .collect()
}
