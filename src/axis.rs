//! Axes, choices and activations: the dimensions in which the assemblies of an application
//! differ.

use std::any::TypeId;
use std::fmt;

/// A dimension of configuration with a closed list of choices, such as the kind of repository
/// (production or dummy) or the outside world (real or mocked).
///
/// An axis is an enumeration and its choices are the variants. Bindings are tagged with choices
/// and an [`Activation`] selects one choice on some or all axes. The list of choices is closed:
/// verification relies on it to know what can be configured.
///
/// Derive it:
///
/// ```
/// #[derive(Clone, Copy, drist::Axis)]
/// enum Repo { Prod, Dummy }
///
/// assert_eq!(<Repo as drist::Axis>::NAME, "repo");
/// assert_eq!(<Repo as drist::Axis>::CHOICES, ["prod", "dummy"]);
/// ```
///
/// The names are the identifiers in lower case with dashes between the words;
/// `#[axis(name = "...")]` on the enumeration and `#[axis(rename = "...")]` on a variant give
/// other names. An implementation by hand lists the names of the choices in `CHOICES` and
/// returns the position of a choice from `index`.
pub trait Axis: Copy + Send + Sync + 'static {
    /// The name of the axis, as it is printed and read: `repo`.
    const NAME: &'static str;
    /// The names of the choices, in the order of their declaration.
    const CHOICES: &'static [&'static str];
    /// The position of the choice in [`Axis::CHOICES`].
    fn index(self) -> usize;
}

/// An axis as a value: its type, its name and the names of its choices.
#[derive(Clone, Copy)]
pub struct AxisInfo {
    type_id: TypeId,
    type_name: &'static str,
    name: &'static str,
    choices: &'static [&'static str],
}

impl AxisInfo {
    /// The description of the axis `A`.
    pub fn of<A: Axis>() -> AxisInfo {
        AxisInfo {
            type_id: TypeId::of::<A>(),
            type_name: std::any::type_name::<A>(),
            name: A::NAME,
            choices: A::CHOICES,
        }
    }

    /// The name of the axis.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The names of the choices, in the order of their declaration.
    pub fn choices(&self) -> &'static [&'static str] {
        self.choices
    }

    /// The choice with the given name, if the axis has one.
    pub fn choice(&self, name: &str) -> Option<Choice> {
        let index = self.choices.iter().position(|c| *c == name)?;
        Some(Choice { axis: *self, index })
    }

    pub(crate) fn type_name(&self) -> &'static str {
        self.type_name
    }

    /// What is wrong with the declaration of the axis, if anything.
    pub(crate) fn defects(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.name.is_empty() {
            out.push(format!("the axis {} has an empty name", self.type_name));
        }
        if self.name.contains([':', ',', ' ']) {
            out.push(format!(
                "the axis name {:?} must not contain ':', ',' or a space",
                self.name
            ));
        }
        if self.choices.is_empty() {
            out.push(format!("the axis {:?} has no choices", self.name));
        }
        for (i, choice) in self.choices.iter().enumerate() {
            if choice.is_empty() {
                out.push(format!("the axis {:?} has an empty choice", self.name));
            }
            if choice.contains([':', ',', ' ']) {
                out.push(format!(
                    "the choice {choice:?} of the axis {:?} must not contain ':', ',' or a space",
                    self.name
                ));
            }
            if self.choices[..i].contains(choice) {
                out.push(format!(
                    "the axis {:?} lists the choice {choice:?} twice",
                    self.name
                ));
            }
        }
        out
    }
}

impl PartialEq for AxisInfo {
    fn eq(&self, other: &AxisInfo) -> bool {
        self.type_id == other.type_id
    }
}

impl Eq for AxisInfo {}

impl std::hash::Hash for AxisInfo {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.type_id.hash(state);
    }
}

impl fmt::Debug for AxisInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.name, self.choices.join(", "))
    }
}

/// One choice on one axis. It prints as `axis:choice`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Choice {
    axis: AxisInfo,
    index: usize,
}

impl Choice {
    /// The choice that a value of an axis stands for.
    pub fn of<A: Axis>(choice: A) -> Choice {
        Choice {
            axis: AxisInfo::of::<A>(),
            index: choice.index(),
        }
    }

    /// The axis the choice belongs to.
    pub fn axis(&self) -> AxisInfo {
        self.axis
    }

    /// The name of the choice.
    pub fn name(&self) -> &'static str {
        self.axis.choices.get(self.index).copied().unwrap_or("?")
    }

    pub(crate) fn index(&self) -> usize {
        self.index
    }

    /// What is wrong with the choice, if anything: only an implementation of [`Axis`] written
    /// by hand can return a position that its list of choices does not have.
    pub(crate) fn defect(&self) -> Option<String> {
        if self.index < self.axis.choices.len() {
            return None;
        }
        Some(format!(
            "the axis {:?} returned the position {} for a choice, and has {} choices",
            self.axis.name,
            self.index,
            self.axis.choices.len()
        ))
    }
}

impl<A: Axis> From<A> for Choice {
    fn from(choice: A) -> Choice {
        Choice::of(choice)
    }
}

impl fmt::Display for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.axis.name, self.name())
    }
}

impl fmt::Debug for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// A conjunction of choices: what a binding is tagged with, what an activation selects, what an
/// exclusion forbids.
///
/// It is implemented for a value of an axis, for a [`Choice`], for tuples of up to eight of
/// them, for arrays, slices and vectors of choices, and for `()`, which is no choice at all:
///
/// ```
/// # use drist::{Activation, Axis};
/// #[derive(Clone, Copy, Axis)]
/// enum Repo { Prod, Dummy }
/// #[derive(Clone, Copy, Axis)]
/// enum Mode { Live, Test }
///
/// let activation = Activation::of((Repo::Prod, Mode::Test));
/// assert_eq!(activation.to_string(), "mode:test, repo:prod");
/// ```
pub trait IntoChoices {
    /// The choices, in order.
    fn into_choices(self) -> Vec<Choice>;
}

impl IntoChoices for () {
    fn into_choices(self) -> Vec<Choice> {
        Vec::new()
    }
}

impl<A: Axis> IntoChoices for A {
    fn into_choices(self) -> Vec<Choice> {
        vec![Choice::of(self)]
    }
}

impl IntoChoices for Choice {
    fn into_choices(self) -> Vec<Choice> {
        vec![self]
    }
}

impl IntoChoices for Vec<Choice> {
    fn into_choices(self) -> Vec<Choice> {
        self
    }
}

impl IntoChoices for &[Choice] {
    fn into_choices(self) -> Vec<Choice> {
        self.to_vec()
    }
}

impl<const N: usize> IntoChoices for [Choice; N] {
    fn into_choices(self) -> Vec<Choice> {
        self.to_vec()
    }
}

macro_rules! tuple_choices {
    ($($t:ident $v:ident),+) => {
        impl<$($t: Into<Choice>),+> IntoChoices for ($($t,)+) {
            fn into_choices(self) -> Vec<Choice> {
                let ($($v,)+) = self;
                vec![$($v.into()),+]
            }
        }
    };
}
tuple_choices!(A a);
tuple_choices!(A a, B b);
tuple_choices!(A a, B b, C c);
tuple_choices!(A a, B b, C c, D d);
tuple_choices!(A a, B b, C c, D d, E e);
tuple_choices!(A a, B b, C c, D d, E e, F f);
tuple_choices!(A a, B b, C c, D d, E e, F f, G g);
tuple_choices!(A a, B b, C c, D d, E e, F f, G g, H h);

/// Choices without exact repetitions, in the order of their first occurrence.
pub(crate) fn unique_choices(choices: &[Choice]) -> Vec<Choice> {
    let mut out: Vec<Choice> = Vec::with_capacity(choices.len());
    for choice in choices {
        if !out.contains(choice) {
            out.push(*choice);
        }
    }
    out
}

/// What is wrong with a conjunction of choices: a choice its axis does not have, or two
/// different choices of one axis.
pub(crate) fn conjunction_defects(choices: &[Choice]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, choice) in choices.iter().enumerate() {
        if let Some(defect) = choice.defect() {
            out.push(defect);
            continue;
        }
        let earlier = choices[..i]
            .iter()
            .find(|c| c.axis == choice.axis && c.index != choice.index && c.defect().is_none());
        if let Some(earlier) = earlier {
            out.push(format!(
                "two choices of the axis {:?}: {:?} and {:?}",
                choice.axis.name,
                earlier.name(),
                choice.name()
            ));
        }
    }
    out
}

/// The choices by the name of the axis, then by the name of the choice.
pub(crate) fn choices_string(choices: &[Choice]) -> String {
    let mut sorted: Vec<&Choice> = choices.iter().collect();
    sorted.sort_by_key(|choice| (choice.axis.name, choice.name()));
    let parts: Vec<String> = sorted.iter().map(|choice| choice.to_string()).collect();
    parts.join(", ")
}

/// A choice on some or all axes.
///
/// An axis without a choice stays open: planning under such a partial activation succeeds as
/// long as no decision depends on the open axis. An activation has at most one choice per axis;
/// a later choice of an axis replaces an earlier one.
///
/// It prints as `axis:choice, axis:choice` in the order of the names, or `(empty)`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Activation {
    choices: Vec<Choice>,
}

impl Activation {
    /// The activation that leaves every axis open.
    pub fn empty() -> Activation {
        Activation::default()
    }

    /// The activation with the given choices.
    pub fn of(choices: impl IntoChoices) -> Activation {
        Activation::empty().with(choices)
    }

    /// The activation with further choices; a choice of an axis that already has one replaces
    /// it.
    pub fn with(mut self, choices: impl IntoChoices) -> Activation {
        for choice in choices.into_choices() {
            self.choices.retain(|c| c.axis != choice.axis);
            self.choices.push(choice);
        }
        self
    }

    /// The choices of the activation.
    pub fn choices(&self) -> &[Choice] {
        &self.choices
    }

    /// The choice on an axis, if the activation has one.
    pub fn choice_of(&self, axis: &AxisInfo) -> Option<Choice> {
        self.choices.iter().copied().find(|c| c.axis == *axis)
    }
}

impl<C: IntoChoices> From<C> for Activation {
    fn from(choices: C) -> Activation {
        Activation::of(choices)
    }
}

impl From<&Activation> for Activation {
    fn from(activation: &Activation) -> Activation {
        activation.clone()
    }
}

impl fmt::Display for Activation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.choices.is_empty() {
            return f.write_str("(empty)");
        }
        f.write_str(&choices_string(&self.choices))
    }
}

impl fmt::Debug for Activation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Activation({self})")
    }
}

/// Reads choices written as `axis:choice`, separated by spaces or commas, against the given
/// axes. It is how a command line and a configuration name choices.
pub fn parse_choices(text: &str, axes: &[AxisInfo]) -> Result<Vec<Choice>, ChoiceParseError> {
    let mut out = Vec::new();
    for word in text.split([' ', ',']).filter(|w| !w.is_empty()) {
        let Some((axis_name, choice_name)) = word.split_once(':') else {
            return Err(ChoiceParseError::Malformed {
                text: word.to_string(),
            });
        };
        let Some(axis) = axes.iter().find(|a| a.name == axis_name) else {
            return Err(ChoiceParseError::UnknownAxis {
                axis: axis_name.to_string(),
                known: axes.iter().map(|a| a.name.to_string()).collect(),
            });
        };
        let Some(choice) = axis.choice(choice_name) else {
            return Err(ChoiceParseError::UnknownChoice {
                axis: axis_name.to_string(),
                choice: choice_name.to_string(),
                known: axis.choices.iter().map(|c| c.to_string()).collect(),
            });
        };
        out.push(choice);
    }
    Ok(out)
}

/// Why a text is not a list of choices; see [`parse_choices`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChoiceParseError {
    /// A word is not of the form `axis:choice`.
    Malformed {
        /// The word.
        text: String,
    },
    /// No axis has the name.
    UnknownAxis {
        /// The name that was given.
        axis: String,
        /// The names of the axes there are.
        known: Vec<String>,
    },
    /// The axis has no such choice.
    UnknownChoice {
        /// The name of the axis.
        axis: String,
        /// The choice that was given.
        choice: String,
        /// The choices the axis has.
        known: Vec<String>,
    },
}

impl fmt::Display for ChoiceParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChoiceParseError::Malformed { text } => write!(
                f,
                "{text:?} is not a choice: a choice is written axis:choice"
            ),
            ChoiceParseError::UnknownAxis { axis, known } if known.is_empty() => {
                write!(f, "unknown axis {axis:?}: there are no axes")
            }
            ChoiceParseError::UnknownAxis { axis, known } => {
                write!(
                    f,
                    "unknown axis {axis:?}: the axes are {}",
                    known.join(", ")
                )
            }
            ChoiceParseError::UnknownChoice {
                axis,
                choice,
                known,
            } => {
                write!(
                    f,
                    "unknown choice {choice:?} of the axis {axis:?}: its choices are {}",
                    known.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for ChoiceParseError {}

/// The axes that a module, an activation and exclusions mention, in the order of their first
/// occurrence, with the mistakes of their declarations.
#[derive(Default)]
pub(crate) struct AxisSpace {
    pub axes: Vec<AxisInfo>,
    /// The axes among them whose declarations have mistakes.
    pub faulty: Vec<AxisInfo>,
    pub defects: Vec<String>,
}

impl AxisSpace {
    pub fn add(&mut self, choices: &[Choice]) {
        for choice in choices {
            let axis = choice.axis;
            if self.axes.contains(&axis) {
                continue;
            }
            let defects = axis.defects();
            if !defects.is_empty() {
                self.faulty.push(axis);
            }
            self.defects.extend(defects);
            if let Some(other) = self.axes.iter().find(|a| a.name == axis.name) {
                self.defects.push(format!(
                    "two axes are named {:?}: {} and {}",
                    axis.name,
                    other.type_name(),
                    axis.type_name()
                ));
            }
            self.axes.push(axis);
        }
    }

    pub fn index_of(&self, axis: &AxisInfo) -> Option<usize> {
        self.axes.iter().position(|a| a == axis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Repo {
        Prod,
        Dummy,
    }
    impl Axis for Repo {
        const NAME: &'static str = "repo";
        const CHOICES: &'static [&'static str] = &["prod", "dummy"];
        fn index(self) -> usize {
            self as usize
        }
    }

    #[derive(Clone, Copy)]
    enum Mode {
        Live,
        Test,
    }
    impl Axis for Mode {
        const NAME: &'static str = "mode";
        const CHOICES: &'static [&'static str] = &["live", "test"];
        fn index(self) -> usize {
            self as usize
        }
    }

    // an axis whose declaration is faulty in every way a hand-written one can be
    #[derive(Clone, Copy)]
    struct Broken(usize);
    impl Axis for Broken {
        const NAME: &'static str = "bro ken";
        const CHOICES: &'static [&'static str] = &["a", "a", ""];
        fn index(self) -> usize {
            self.0
        }
    }

    // another type with the name of Repo
    #[derive(Clone, Copy)]
    struct OtherRepo;
    impl Axis for OtherRepo {
        const NAME: &'static str = "repo";
        const CHOICES: &'static [&'static str] = &["only"];
        fn index(self) -> usize {
            0
        }
    }

    #[test]
    fn a_later_choice_of_an_axis_replaces_an_earlier_one() {
        let activation = Activation::of((Repo::Prod, Mode::Live)).with(Repo::Dummy);
        assert_eq!(activation.choices().len(), 2);
        assert_eq!(
            activation.choice_of(&AxisInfo::of::<Repo>()),
            Some(Choice::of(Repo::Dummy))
        );
        assert_eq!(
            activation.choice_of(&AxisInfo::of::<Mode>()),
            Some(Choice::of(Mode::Live))
        );
        assert_eq!(Activation::empty().choice_of(&AxisInfo::of::<Repo>()), None);
    }

    #[test]
    fn activations_are_compared_as_sets_would_not_be() {
        // the order of the choices is not part of the meaning, but equality is structural: the
        // printed form is the canonical one
        let a = Activation::of((Repo::Prod, Mode::Test));
        let b = Activation::of((Mode::Test, Repo::Prod));
        assert_eq!(a.to_string(), b.to_string());
    }

    #[test]
    fn a_conjunction_must_not_contradict_itself() {
        assert!(conjunction_defects(&(Repo::Prod, Mode::Test).into_choices()).is_empty());
        assert!(conjunction_defects(&(Repo::Prod, Repo::Prod).into_choices()).is_empty());
        assert_eq!(
            conjunction_defects(&(Repo::Prod, Repo::Dummy).into_choices()).len(),
            1
        );
        // a position that the axis does not have is reported once, as that
        assert_eq!(conjunction_defects(&[Choice::of(Broken(7))]).len(), 1);
    }

    #[test]
    fn exact_repetitions_are_dropped() {
        let unique = unique_choices(&(Repo::Prod, Mode::Test, Repo::Prod).into_choices());
        assert_eq!(unique, (Repo::Prod, Mode::Test).into_choices());
    }

    #[test]
    fn choices_are_read_from_text() {
        let axes = [AxisInfo::of::<Repo>(), AxisInfo::of::<Mode>()];
        assert_eq!(
            parse_choices("repo:dummy mode:live", &axes),
            Ok((Repo::Dummy, Mode::Live).into_choices())
        );
        assert_eq!(
            parse_choices("repo:dummy,mode:live", &axes),
            Ok((Repo::Dummy, Mode::Live).into_choices())
        );
        assert_eq!(parse_choices("", &axes), Ok(Vec::new()));
        assert!(matches!(
            parse_choices("repo", &axes),
            Err(ChoiceParseError::Malformed { .. })
        ));
        assert!(matches!(
            parse_choices("scene:managed", &axes),
            Err(ChoiceParseError::UnknownAxis { .. })
        ));
        assert!(matches!(
            parse_choices("repo:nope", &axes),
            Err(ChoiceParseError::UnknownChoice { .. })
        ));
    }

    #[test]
    fn the_axis_space_reports_faulty_and_clashing_declarations() {
        let mut space = AxisSpace::default();
        space.add(&(Repo::Prod, Mode::Live).into_choices());
        space.add(&[Choice::of(Repo::Dummy)]);
        assert_eq!(space.axes.len(), 2);
        assert!(space.defects.is_empty());
        assert_eq!(space.index_of(&AxisInfo::of::<Mode>()), Some(1));

        space.add(&[Choice::of(OtherRepo)]);
        assert_eq!(space.defects.len(), 1, "{:?}", space.defects);

        let mut broken = AxisSpace::default();
        broken.add(&[Choice::of(Broken(0))]);
        // the name with a space, the repeated choice and the empty choice
        assert_eq!(broken.defects.len(), 3, "{:?}", broken.defects);
    }
}
