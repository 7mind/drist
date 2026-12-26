//! The application, and what a launch decides before it constructs anything.

use std::io::{IsTerminal, Write};

use crate::axis::{Activation, AxisInfo};
use crate::cli::{
    self, ArgDef, EXAMPLE, EntrypointArgs, GlobalArgsSchema, ParserDef, ParserSchema, RoleAppArgs,
    RoleArgs,
};
use crate::dsl::{make, many};
use crate::key::DIKey;
use crate::module;
use crate::module::Module;

use super::activation::parse_choice_words;
use super::bundled::{EntryTag, ServiceEntry, TaskEntry};
use super::error::{CommandLineError, DeclarationError, LaunchError, LaunchFailure};
use super::info::{
    ActivationInfo, AppInfo, Discovery, RoleBinding, RolesInfo, discover, role_list,
};
use super::logger::{Format, Level, Logger};
use super::output::Output;
use super::role::Runner;
use super::signal::{Interrupt, ShutdownInitiator};

/// A role application: a module with roles, and how the launcher treats it.
///
/// An `App` is a value: launching it changes nothing, and the same value may be launched again,
/// also from several threads at once. A test may copy it and change its module with
/// [`App::with_module`].
#[derive(Clone, Debug)]
pub struct App {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) module: Module,
    pub(crate) default_activation: Activation,
    pub(crate) required: Vec<RoleArgs>,
    pub(crate) options: ParserDef,
}

/// The name of an application that has none, in the help.
const DEFAULT_NAME: &str = "launcher";
const TRY_HELP: &str = "Try ':help' to get application specific help";

/// The options of the launcher itself.
pub(crate) struct LauncherOptions {
    pub def: ParserDef,
    pub log_level: ArgDef,
    pub log_format: ArgDef,
    pub choice: ArgDef,
}

pub(crate) fn launcher_options() -> LauncherOptions {
    let mut def = ParserDef::new();
    let log_level = def.arg(
        "log-level-root",
        "ll",
        "root log level",
        "{trace|debug|info|warn|error|critical}",
    );
    let log_format = def.arg("log-format", "lf", "log format", "{text|json}");
    let choice = def.arg(
        "use",
        "u",
        "activate a choice on functionality axis",
        "<axis>:<choice>",
    );
    LauncherOptions {
        def,
        log_level,
        log_format,
        choice,
    }
}

impl App {
    /// The application `name` with the components and roles of `module`, no default
    /// activation, no required roles and no options of its own.
    pub fn new(name: impl Into<String>, module: impl Into<Module>) -> App {
        App {
            name: name.into(),
            version: String::new(),
            module: module.into(),
            default_activation: Activation::empty(),
            required: Vec::new(),
            options: ParserDef::new(),
        }
    }

    /// The application with a version, shown in the log at startup and in the help.
    pub fn version(mut self, version: impl Into<String>) -> App {
        self.version = version.into();
        self
    }

    /// The application with the choices that apply when the command line leaves an axis open.
    /// A choice given with `-u` replaces the default on its axis.
    pub fn default_activation(mut self, activation: impl Into<Activation>) -> App {
        self.default_activation = activation.into();
        self
    }

    /// The application with a role that every launch runs, after the roles of the command line.
    /// A role that the command line names as well runs once, with the arguments from there.
    /// Repeated calls add roles, in order.
    pub fn required_role(mut self, role: RoleArgs) -> App {
        self.required.push(role);
        self
    }

    /// The application with options of its own. They precede the first role on the command
    /// line, and components read them from the parsed command line, [`RoleAppArgs`].
    pub fn options(mut self, options: &ParserDef) -> App {
        self.options = options.clone();
        self
    }

    /// The module of the application.
    pub fn module(&self) -> &Module {
        &self.module
    }

    /// The application with another module, for example one whose bindings a test overrides.
    pub fn with_module(mut self, module: impl Into<Module>) -> App {
        self.module = module.into();
        self
    }

    fn display_name(&self) -> &str {
        if self.name.is_empty() {
            DEFAULT_NAME
        } else {
            &self.name
        }
    }

    /// The options of the launcher followed by those of the application. Declaring them again
    /// finds the mistakes of both, and an option of the application that the launcher has.
    pub(crate) fn merged_options(&self, launcher: &LauncherOptions) -> ParserDef {
        let mut merged = ParserDef::new();
        for def in [&launcher.def, &self.options] {
            for option in def.enumerate() {
                let short = option.short.as_deref().unwrap_or("");
                if option.takes_value {
                    merged.arg(&option.long, short, &option.doc, &option.value_doc);
                } else {
                    merged.flag(&option.long, short, &option.doc);
                }
            }
        }
        merged
    }

    /// The description of the command line that `:help` prints.
    pub(crate) fn schema(
        &self,
        options: &ParserDef,
        available: &[RoleBinding],
        axes: &[AxisInfo],
    ) -> ParserSchema {
        let title = if self.name.is_empty() {
            "role application launcher".to_string()
        } else {
            format!("{} {}", self.name, self.version).trim().to_string()
        };
        let name = self.display_name();
        let doc = format!(
            "{title}\n\nGeneral commandline format:\n\n  * {name} [launcher options] [:role-name [role options] -- <role-args>]"
        );
        let mut notes =
            format!("Notes:\n\n  * Example:\n\n    {name} :help :my-role -- my-role-arg :role2");
        if !axes.is_empty() {
            notes.push_str("\n\nAvailable functionality choices:\n");
            for axis in axes {
                notes.push_str(&format!(
                    "\n  - {}: {}",
                    axis.name(),
                    axis.choices().join(", ")
                ));
            }
        }
        ParserSchema {
            global_args_schema: GlobalArgsSchema {
                parser: options.clone(),
                doc,
                notes,
            },
            descriptors: available.iter().map(|r| r.descriptor.schema()).collect(),
        }
    }

    /// The module that is planned: what the launcher provides, overridden by the application.
    pub(crate) fn launcher_module(&self, parts: Parts, discovery: &Discovery) -> Module {
        // the sets of all roles of the application, for :all-tasks and :all-roles, in the order
        // of their declaration; an element exists under the condition of the binding it stands
        // for
        let mut tasks = many::<TaskEntry>();
        let mut services = many::<ServiceEntry>();
        for variant in &discovery.variants {
            let bundled = discovery
                .available
                .iter()
                .any(|r| r.descriptor.id() == variant.role && r.bundled);
            if bundled {
                continue;
            }
            let entry = EntryTag {
                role: variant.role.clone(),
                is_async: variant.tag.is_async,
            };
            let tags = variant.binding.tags().to_vec();
            let id = variant.role.clone();
            match variant.tag.runner {
                Runner::Task { element, .. } => {
                    let functoid = element(variant.binding.key()).map(move |task| TaskEntry {
                        id: id.clone(),
                        task,
                    });
                    tasks = tasks.add(functoid).tagged(tags).annotated(entry);
                }
                Runner::Service { element, .. } => {
                    let functoid =
                        element(variant.binding.key()).map(move |service| ServiceEntry {
                            id: id.clone(),
                            service,
                        });
                    services = services.add(functoid).tagged(tags).annotated(entry);
                }
            }
        }
        let launcher = module![
            make::<RoleAppArgs>().from_value(parts.args),
            make::<RolesInfo>().from_value(parts.info),
            make::<ActivationInfo>().from_value(ActivationInfo { axes: parts.axes }),
            make::<AppInfo>().from_value(AppInfo {
                name: self.name.clone(),
                version: self.version.clone(),
            }),
            make::<ShutdownInitiator>().from_value(parts.shutdown),
            make::<Interrupt>().from_value(parts.interrupt),
            make::<Logger>().from_value(parts.logger),
            make::<Output>().from_value(parts.output),
            make::<ParserSchema>().from_value(parts.schema),
            tasks,
            services,
        ];
        launcher.overridden_by(&self.module)
    }

    /// Decides what a launch does, without constructing anything.
    pub(crate) fn prepare(
        &self,
        args: &[String],
        sinks: Sinks,
        interrupt: Interrupt,
    ) -> Result<Launch, LaunchError> {
        let refused = |error: CommandLineError, message: String| {
            LaunchError::of(LaunchFailure::CommandLine { error, message })
        };
        let mut parsed = match cli::parse(args) {
            Ok(parsed) => parsed,
            Err(duplicated) => {
                let message = format!("{duplicated}\n\n{EXAMPLE}");
                return Err(refused(
                    CommandLineError::DuplicatedRoles(duplicated),
                    message,
                ));
            }
        };
        let launcher = launcher_options();
        let options = self.merged_options(&launcher);
        if let Err(errors) = options.validate() {
            return Err(LaunchError::of(LaunchFailure::Declaration(
                DeclarationError::AppOptions(errors),
            )));
        }
        if let Err(usage) = options.check(&parsed.global_parameters, false) {
            let error = CommandLineError::GlobalArguments(usage);
            let message = format!("{error}\n\n{TRY_HELP}");
            return Err(refused(error, message));
        }
        let logger = logger_for(&parsed.global_parameters, &launcher, sinks.log)?;

        let discovery = discover(&self.module);
        if !discovery.errors.is_empty() {
            return Err(LaunchError {
                failures: discovery
                    .errors
                    .iter()
                    .cloned()
                    .map(LaunchFailure::Declaration)
                    .collect(),
            });
        }
        parsed.roles = with_required(parsed.roles, &self.required);
        let mut info = RolesInfo {
            available: discovery.available.clone(),
            required: Vec::new(),
        };
        let mut unknown = Vec::new();
        for role in &parsed.roles {
            match info.find(&role.role) {
                Some(found) => {
                    let found = found.clone();
                    info.required.push(found);
                }
                None => unknown.push(role.role.clone()),
            }
        }
        if !unknown.is_empty() {
            let error = CommandLineError::UnknownRoles { roles: unknown };
            let message = format!("{error}\n\n{}", role_list(&info.available));
            return Err(refused(error, message));
        }
        if info.required.is_empty() {
            let error = CommandLineError::NoRoles;
            let message = format!("{error}\n\n{}", role_list(&info.available));
            return Err(refused(error, message));
        }
        let mut roots = Vec::new();
        let mut runners = Vec::new();
        for (role, given) in info.required.iter().zip(&parsed.roles) {
            let descriptor = &role.descriptor;
            if let Err(usage) = descriptor
                .option_defs()
                .check(&given.role_parameters, descriptor.free_args_allowed())
            {
                let error = CommandLineError::RoleArguments {
                    role: descriptor.id().to_string(),
                    error: usage,
                };
                let message = format!("{error}\n\n{TRY_HELP}");
                return Err(refused(error, message));
            }
            roots.push(role.key.clone());
            runners.push(discovery.tag(descriptor.id()).runner);
        }

        let axes = self.module.axes();
        let given = parsed.global_parameters.find_values(&launcher.choice);
        let choices =
            parse_choice_words(given.iter().map(|v| v.value.as_str()), &axes).map_err(|error| {
                let message = error.to_string();
                refused(CommandLineError::Choice(error), message)
            })?;
        let activation = self.default_activation.clone().with(choices);

        let shutdown = ShutdownInitiator::new();
        let schema = self.schema(&options, &info.available, &axes);
        let module = self.launcher_module(
            Parts {
                args: parsed.clone(),
                info: info.clone(),
                axes,
                logger: logger.clone(),
                output: sinks.output,
                shutdown: shutdown.clone(),
                interrupt: interrupt.clone(),
                schema,
            },
            &discovery,
        );
        Ok(Launch {
            args: parsed,
            logger,
            info,
            runners,
            activation,
            module,
            roots,
            shutdown,
            interrupt,
        })
    }
}

/// The values that the launcher puts into the module of the application.
pub(crate) struct Parts {
    pub args: RoleAppArgs,
    pub info: RolesInfo,
    pub axes: Vec<AxisInfo>,
    pub logger: Logger,
    pub output: Output,
    pub shutdown: ShutdownInitiator,
    pub interrupt: Interrupt,
    pub schema: ParserSchema,
}

/// Where a launch writes.
pub(crate) struct Sinks {
    pub output: Output,
    pub log: Box<dyn Write + Send>,
}

/// What a launch decided before it constructs anything.
pub(crate) struct Launch {
    /// The command line, with the required roles.
    pub args: RoleAppArgs,
    pub logger: Logger,
    pub info: RolesInfo,
    /// How to call each role of `info.required`, in the same order.
    pub runners: Vec<Runner>,
    pub activation: Activation,
    pub module: Module,
    pub roots: Vec<DIKey>,
    pub shutdown: ShutdownInitiator,
    pub interrupt: Interrupt,
}

fn logger_for(
    global: &EntrypointArgs,
    launcher: &LauncherOptions,
    sink: Box<dyn Write + Send>,
) -> Result<Logger, LaunchError> {
    let refused = |error: CommandLineError| {
        let message = error.to_string();
        LaunchError::of(LaunchFailure::CommandLine { error, message })
    };
    let level = match global.find_value(&launcher.log_level) {
        Some(value) => value
            .value
            .parse::<Level>()
            .map_err(|e| refused(CommandLineError::LogLevel(e)))?,
        None => Level::Info,
    };
    let format = match global.find_value(&launcher.log_format) {
        Some(value) => value
            .value
            .parse::<Format>()
            .map_err(|e| refused(CommandLineError::LogFormat(e)))?,
        None => Format::Text,
    };
    Ok(Logger::new(sink, level, format))
}

/// Adds the required roles that the command line does not name.
fn with_required(roles: Vec<RoleArgs>, required: &[RoleArgs]) -> Vec<RoleArgs> {
    let mut out = roles;
    for role in required {
        if !out.iter().any(|r| r.role == role.role) {
            out.push(role.clone());
        }
    }
    out
}

/// Whether the standard output shows colours: a terminal, without `NO_COLOR` and not a dumb
/// one.
pub(crate) fn stdout_colors() -> bool {
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
    let dumb = std::env::var_os("TERM").is_some_and(|t| t == "dumb");
    std::io::stdout().is_terminal() && !no_color && !dumb
}
