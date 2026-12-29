//! The words a person has for their workspaces and for their own commands.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Both are empty until somebody fills them: a workspace is shown as the
/// compositor names it, and a command as it is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Names {
    /// What the shell shows for a workspace, by its whole name in the
    /// compositor: `"19:wb": "web"`.
    #[serde(default)]
    pub workspaces: BTreeMap<String, String>,
    /// What the sheet of keys says for a command, by how the command starts:
    /// `"my-script": "Apps: Do the thing"`. The word before the colon is the
    /// heading it stands under, when the sheet has one of that name.
    #[serde(default)]
    pub keys: BTreeMap<String, String>,
}

impl Names {
    /// An empty name is no name.
    pub(super) fn sanitized(self) -> Names {
        let clean = |map: BTreeMap<String, String>| {
            map.into_iter()
                .map(|(key, name)| (key.trim().to_string(), name.trim().to_string()))
                .filter(|(key, name)| !key.is_empty() && !name.is_empty())
                .collect()
        };
        Names {
            workspaces: clean(self.workspaces),
            keys: clean(self.keys),
        }
    }
}
