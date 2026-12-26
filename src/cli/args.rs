use super::schema::ArgDef;

/// A parsed command line: the arguments of the application and those of each role, in the order
/// of the command line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoleAppArgs {
    /// The arguments before the first role.
    pub global_parameters: EntrypointArgs,
    /// The roles in the order of the command line; a role named twice is listed twice.
    pub roles: Vec<RoleArgs>,
}

/// The arguments of one role.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoleArgs {
    /// The name of the role, without the colon.
    pub role: String,
    /// The arguments that follow the name of the role, up to the next role.
    pub role_parameters: EntrypointArgs,
}

/// The arguments of the application or of one role.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EntrypointArgs {
    /// The arguments as they were given.
    pub raw: Vec<String>,
    /// The options without a value, in order; a flag given twice is listed twice.
    pub flags: Vec<RawFlag>,
    /// The options with a value, in order.
    pub values: Vec<RawValue>,
    /// The arguments that are not options.
    pub free_args: Vec<String>,
}

/// An option without a value. `name` is what followed the dashes: both `-v` and `--v` give the
/// name `v`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawFlag {
    /// The name of the option, without dashes.
    pub name: String,
}

/// An option with a value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawValue {
    /// The name of the option, without dashes.
    pub name: String,
    /// The value as it was given.
    pub value: String,
}

impl EntrypointArgs {
    /// Returns the first value of the option, under either of its names.
    pub fn find_value(&self, parameter: &ArgDef) -> Option<&RawValue> {
        self.values.iter().find(|v| parameter.matches(&v.name))
    }

    /// Returns every value of the option, under either of its names, in order.
    pub fn find_values(&self, parameter: &ArgDef) -> Vec<&RawValue> {
        self.values
            .iter()
            .filter(|v| parameter.matches(&v.name))
            .collect()
    }

    /// Tells whether the option was given as a flag, under either of its names.
    pub fn has_flag(&self, parameter: &ArgDef) -> bool {
        self.flags.iter().any(|f| parameter.matches(&f.name))
    }
}
