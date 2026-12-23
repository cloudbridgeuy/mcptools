use super::names::{BinaryName, CommandPath};

pub(super) struct Restriction {
    binary: &'static str,
    pub target: Target,
    pub lift: Lift,
}

pub(super) enum Target {
    Command(&'static [&'static str]),
    AnyWord(&'static [&'static str]),
    LastWordWithArgs(&'static [&'static str]),
    Flags(&'static [&'static str]),
    Unfixed {
        flag: &'static str,
        value: &'static str,
    },
}

#[derive(Clone, Copy)]
pub(super) enum Lift {
    Never,
    When(&'static [Condition]),
}

pub(super) enum Condition {
    WriteExposure,
    RequiredFlag(&'static [&'static str]),
    JsonObjectArg,
    NoArgs,
    WithoutFlags(&'static [&'static str]),
    SeparateValuesOnlyFor(&'static [&'static str]),
}

impl Restriction {
    pub fn bans(&self, name: &[&str], has_args: bool) -> bool {
        match self.target {
            Target::Command(words) => name[1..] == *words,
            Target::AnyWord(words) => name[1..].iter().any(|word| words.contains(word)),
            Target::LastWordWithArgs(words) => {
                has_args && name.last().is_some_and(|last| words.contains(last))
            }
            Target::Flags(_) | Target::Unfixed { .. } => false,
        }
    }
}

pub(super) fn restrictions(binary: &BinaryName) -> impl Iterator<Item = &'static Restriction> + '_ {
    RESTRICTIONS
        .iter()
        .filter(|row| binary.as_str().eq_ignore_ascii_case(row.binary))
}

pub(super) fn lift_conditions(
    binary: &BinaryName,
    path: &CommandPath,
) -> Option<&'static [Condition]> {
    let name: Vec<&str> = path.words().iter().map(|word| word.as_str()).collect();
    restrictions(binary).find_map(|row| match (&row.target, row.lift) {
        (Target::Command(words), Lift::When(conditions)) if name[1..] == **words => {
            Some(conditions)
        }
        _ => None,
    })
}

const REX_BLOCK: &[&str] = &["-b", "--block"];
const REX_VALUE_FLAGS: &[&str] = &[
    "-b",
    "--block",
    "-s",
    "--session",
    "-w",
    "--window",
    "-c",
    "--cwd",
    "-C",
    "--client",
    "--action",
    "--color",
    "--format",
    "--label",
    "--ratio",
    "--split",
    "--timeout",
];
const REX_TERMINAL: Lift = Lift::When(&[
    Condition::WriteExposure,
    Condition::RequiredFlag(REX_BLOCK),
    Condition::SeparateValuesOnlyFor(REX_VALUE_FLAGS),
]);

const RESTRICTIONS: &[Restriction] = &[
    Restriction {
        binary: "rex",
        target: Target::Command(&["capture"]),
        lift: REX_TERMINAL,
    },
    Restriction {
        binary: "rex",
        target: Target::Command(&["send"]),
        lift: REX_TERMINAL,
    },
    Restriction {
        binary: "rex",
        target: Target::Command(&["send-key"]),
        lift: REX_TERMINAL,
    },
    Restriction {
        binary: "rex",
        target: Target::Command(&["split"]),
        lift: Lift::When(&[
            Condition::WriteExposure,
            Condition::RequiredFlag(REX_BLOCK),
            Condition::NoArgs,
            Condition::WithoutFlags(&["--shell", "--env", "--interactive", "--wait"]),
            Condition::SeparateValuesOnlyFor(REX_VALUE_FLAGS),
        ]),
    },
    Restriction {
        binary: "rex",
        target: Target::Command(&["api", "call", "session.new_layer"]),
        lift: Lift::When(&[
            Condition::WriteExposure,
            Condition::JsonObjectArg,
            Condition::SeparateValuesOnlyFor(REX_VALUE_FLAGS),
        ]),
    },
    Restriction {
        binary: "rex",
        target: Target::AnyWord(&[
            "api", "call", "capture", "cp", "do", "new", "open", "run", "send", "send-key",
            "server", "split",
        ]),
        lift: Lift::Never,
    },
    Restriction {
        binary: "rex",
        target: Target::LastWordWithArgs(&["block", "client", "rex", "session", "window"]),
        lift: Lift::Never,
    },
    Restriction {
        binary: "rex",
        target: Target::Flags(&["-S", "--server"]),
        lift: Lift::Never,
    },
    Restriction {
        binary: "rex",
        target: Target::Unfixed {
            flag: "--autostart",
            value: "false",
        },
        lift: Lift::Never,
    },
];
