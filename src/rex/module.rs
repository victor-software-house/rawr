//! `rawr.lua`: one Rex action per command rawr lists, rendered from the
//! Clap command tree, so `rex do rawr_<command>` takes the arguments the
//! command takes and fails the same way.
//!
//! Each action runs the binary with `--input - --input-format json --format
//! json`, its arguments as the JSON document on stdin, and returns the
//! decoded result, or raises the message of the JSON error.

use clap::{Arg, ArgAction, Command};
use ctl_core::prelude::formatdoc;

/// The commands that are also Rex actions, by their path under `rawr`.
pub(crate) const ACTIONS: &[&str] = &["resume", "status"];

/// The arguments no action declares: help and version, the input document's
/// own flags, and ctl-core's output flags, which the action sets itself.
const SKIPPED: [&str; 10] = [
    "help",
    "version",
    "input",
    "input_format",
    "format",
    "json",
    "stream",
    "color",
    "no_color",
    "quiet",
];

/// Lua's reserved words, which cannot name a table field bare.
const KEYWORDS: [&str; 22] = [
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in",
    "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

/// The type Rex checks an action's argument against, and whether it may be
/// left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slot {
    pub(crate) kind: SlotKind,
    pub(crate) optional: bool,
}

/// What an argument holds, in Rex's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotKind {
    /// A flag that takes no value.
    Boolean,
    /// An argument that takes several values.
    Array,
    /// Any other argument.
    String,
}

impl Slot {
    /// The type as `rex.action`'s `args` writes it, such as `string?`.
    pub(crate) fn rex_type(self) -> String {
        let kind = match self.kind {
            SlotKind::Boolean => "boolean",
            SlotKind::Array => "array",
            SlotKind::String => "string",
        };
        if self.optional {
            format!("{kind}?")
        } else {
            kind.to_owned()
        }
    }
}

/// The arguments of `command`, a built command, that an action declares,
/// each by the key the input document takes: its long name, else a
/// positional's id.
pub(crate) fn slots(command: &Command) -> Vec<(String, Slot)> {
    command
        .get_arguments()
        .filter(|arg| !arg.is_hide_set() && !SKIPPED.contains(&arg.get_id().as_str()))
        .filter_map(|arg| {
            let key = match arg.get_long() {
                Some(long) => long.to_owned(),
                None if arg.is_positional() => arg.get_id().as_str().to_owned(),
                None => return None,
            };
            Some((key, slot(arg)))
        })
        .collect()
}

fn slot(arg: &Arg) -> Slot {
    let several = matches!(arg.get_action(), ArgAction::Append)
        || arg
            .get_num_args()
            .is_some_and(|range| range.max_values() > 1);
    let kind = if !arg.get_action().takes_values() {
        SlotKind::Boolean
    } else if several {
        SlotKind::Array
    } else {
        SlotKind::String
    };
    Slot {
        kind,
        optional: !arg.is_required_set(),
    }
}

/// `rawr.lua` for the binary at `exe`: the shared `run` function, then one
/// `rex.action` for each of [`ACTIONS`] that `command` has. The file does
/// nothing when the binary is gone.
pub(crate) fn render(command: &Command, exe: &str) -> String {
    let mut command = command.clone();
    command.build();
    let version = command.get_version().unwrap_or_default().to_owned();
    let mut lua = formatdoc! {r#"
        -- Written by rawr {version}. rawr setup rex rewrites it.
        local bin = {bin}
        local probe = io.open(bin, "r")
        if not probe then return end
        probe:close()

        local function run(path, ctx, args)
          local argv = {{ bin }}
          for _, word in ipairs(path) do argv[#argv + 1] = word end
          for _, word in ipairs({{ "--input", "-", "--input-format", "json", "--format", "json" }}) do
            argv[#argv + 1] = word
          end
          local input = next(args or {{}}) == nil and "{{}}" or rex.json.encode(args)
          local r, err = rex.exec(argv, {{
            stdin = input,
            env = {{ REX_SESSION = ctx.session_id or false, REX_BLOCK = ctx.block_id or false }},
          }})
          if not r then error(err, 0) end
          if not r.ok then
            local ok, body = pcall(rex.json.decode, r.stderr)
            if ok and type(body) == "table" and type(body.error) == "table" then
              local message = type(body.error.message) == "string" and body.error.message or r.stderr
              local causes = type(body.error.causes) == "table" and body.error.causes or {{}}
              for _, cause in ipairs(causes) do
                message = message .. ": " .. tostring(cause)
              end
              local problems = type(body.error.problems) == "table" and body.error.problems or {{}}
              for _, problem in ipairs(problems) do
                if type(problem) == "table" then
                  message = message .. "\n" .. tostring(problem.field or "") .. ": " .. tostring(problem.message)
                end
              end
              error(message, 0)
            end
            error(r.stderr, 0)
          end
          return rex.json.decode(r.stdout)
        end
    "#, bin = lua_string(exe)};
    for name in ACTIONS {
        if let Some(sub) = command.find_subcommand(name) {
            lua.push('\n');
            lua.push_str(&action(&[name], sub));
        }
    }
    lua
}

/// One `rex.action` for the command at `path`.
fn action(path: &[&str], command: &Command) -> String {
    let about = command.get_about().map_or_default(ToString::to_string);
    let description = command
        .get_long_about()
        .map_or_else(|| about.clone(), ToString::to_string);
    let args: Vec<String> = slots(command)
        .into_iter()
        .map(|(key, slot)| format!("{} = {}", lua_key(&key), lua_string(&slot.rex_type())))
        .collect();
    let args = if args.is_empty() {
        "{}".to_owned()
    } else {
        format!("{{ {} }}", args.join(", "))
    };
    let words: Vec<String> = path.iter().map(|word| lua_string(word)).collect();
    formatdoc! {"
        rex.action{{
          name = {name},
          title = {title},
          description = {description},
          args = {args},
          run = function(ctx, args) return run({{ {words} }}, ctx, args) end,
        }}
    ",
        name = lua_string(&format!("rawr_{}", path.join("_"))),
        title = lua_string(&about),
        description = lua_string(&description),
        words = words.join(", "),
    }
}

/// `key` as a Lua table key: bare when it is a name, else in brackets.
fn lua_key(key: &str) -> String {
    let mut chars = key.chars();
    let name = chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !KEYWORDS.contains(&key);
    if name {
        key.to_owned()
    } else {
        format!("[{}]", lua_string(key))
    }
}

/// `text` as a double-quoted Lua string. A backslash, a quote and each
/// control character are escaped, so no text ends the string early.
pub(crate) fn lua_string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for c in text.chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            c if c.is_control() => {
                let mut bytes = [0; 4];
                for byte in c.encode_utf8(&mut bytes).bytes() {
                    quoted.push('\\');
                    for digit in [byte / 100, byte / 10 % 10, byte % 10] {
                        quoted.push(char::from(b'0' + digit));
                    }
                }
            }
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests;
