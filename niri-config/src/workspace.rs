use knuffel::errors::DecodeError;

use crate::LayoutPart;

#[derive(knuffel::Decode, Debug, Clone, PartialEq)]
pub struct Workspace {
    #[knuffel(argument)]
    pub name: WorkspaceName,
    #[knuffel(children(name = "open-on-output"), unwrap(argument))]
    pub open_on_output: Vec<String>,
    #[knuffel(child)]
    pub layout: Option<WorkspaceLayoutPart>,
    /// ashd: hidden (scratchpad) workspace.
    ///
    /// A hidden workspace never becomes the active workspace of a monitor: it is skipped by
    /// workspace navigation and gestures, not shown in the overview, and its windows are left out
    /// of the recent-windows switcher. Windows are moved there and back explicitly (e.g. with
    /// `hide-window` / `unhide-window`).
    #[knuffel(child)]
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceName(pub String);

#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceLayoutPart(pub LayoutPart);

impl<S: knuffel::traits::ErrorSpan> knuffel::Decode<S> for WorkspaceLayoutPart {
    fn decode_node(
        node: &knuffel::ast::SpannedNode<S>,
        ctx: &mut knuffel::decode::Context<S>,
    ) -> Result<Self, DecodeError<S>> {
        for child in node.children() {
            let name = &**child.node_name;

            // Check for disallowed properties.
            //
            // - empty-workspace-above-first is a monitor-level concept.
            // - ashd: so are create-workspaces-by-index and fullscreen-workspaces.
            // - insert-hint customization could make sense for workspaces, however currently it is
            //   also handled at the monitor level (since insert hints in-between workspaces are a
            //   monitor-level concept), so for now this config option would do nothing.
            if matches!(
                name,
                "empty-workspace-above-first"
                    | "insert-hint"
                    | "create-workspaces-by-index"
                    | "fullscreen-workspaces"
            ) {
                ctx.emit_error(DecodeError::unexpected(
                    child,
                    "node",
                    format!("node `{name}` is not allowed inside `workspace.layout`"),
                ));
            }
        }

        LayoutPart::decode_node(node, ctx).map(Self)
    }
}

impl<S: knuffel::traits::ErrorSpan> knuffel::DecodeScalar<S> for WorkspaceName {
    fn type_check(
        type_name: &Option<knuffel::span::Spanned<knuffel::ast::TypeName, S>>,
        ctx: &mut knuffel::decode::Context<S>,
    ) {
        if let Some(type_name) = &type_name {
            ctx.emit_error(DecodeError::unexpected(
                type_name,
                "type name",
                "no type name expected for this node",
            ));
        }
    }

    fn raw_decode(
        val: &knuffel::span::Spanned<knuffel::ast::Literal, S>,
        ctx: &mut knuffel::decode::Context<S>,
    ) -> Result<WorkspaceName, DecodeError<S>> {
        #[derive(Debug)]
        struct WorkspaceNameSet(Vec<String>);
        match &**val {
            knuffel::ast::Literal::String(ref s) => {
                let mut name_set: Vec<String> = match ctx.get::<WorkspaceNameSet>() {
                    Some(h) => h.0.clone(),
                    None => Vec::new(),
                };

                if name_set.iter().any(|name| name.eq_ignore_ascii_case(s)) {
                    ctx.emit_error(DecodeError::unexpected(
                        val,
                        "named workspace",
                        format!("duplicate named workspace: {s}"),
                    ));
                    return Ok(Self(String::new()));
                }

                name_set.push(s.to_string());
                ctx.set(WorkspaceNameSet(name_set));
                Ok(Self(s.clone().into()))
            }
            _ => {
                ctx.emit_error(DecodeError::unsupported(
                    val,
                    "workspace names must be strings",
                ));
                Ok(Self(String::new()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Config;

    #[test]
    fn parse_hidden_workspace() {
        let config = Config::parse_mem(
            r#"
            workspace "main"
            workspace "scratch" {
                hidden
            }
            workspace "other" {
                open-on-output "DP-1"
                layout {
                    gaps 4
                }
            }
            "#,
        )
        .unwrap();

        let hidden: Vec<_> = config
            .workspaces
            .iter()
            .map(|ws| (ws.name.0.as_str(), ws.hidden))
            .collect();
        assert_eq!(
            hidden,
            [("main", false), ("scratch", true), ("other", false)]
        );
    }

    #[test]
    fn hidden_takes_no_arguments() {
        assert!(Config::parse_mem(r#"workspace "scratch" { hidden "yes"; }"#).is_err());
    }

    #[test]
    fn parse_share_width_up_to() {
        assert_eq!(Config::parse_mem("").unwrap().layout.share_width_up_to, 0);

        // Per output and per workspace as well.
        let config = Config::parse_mem(
            r#"
            layout { share-width-up-to 2; }
            output "eDP-1" { layout { share-width-up-to 3; }; }
            workspace "a" { layout { share-width-up-to 0; }; }
            "#,
        )
        .unwrap();
        assert_eq!(config.layout.share_width_up_to, 2);
        let part = config.outputs.0[0].layout.as_ref().unwrap();
        assert_eq!(part.share_width_up_to, Some(3));
        let part = &config.workspaces[0].layout.as_ref().unwrap().0;
        assert_eq!(part.share_width_up_to, Some(0));

        for wrong in ["-1", "0.5", "", "256"] {
            let text = format!("layout {{ share-width-up-to {wrong}; }}");
            assert!(Config::parse_mem(&text).is_err(), "{wrong}");
        }
    }

    #[test]
    fn parse_create_workspaces_by_index() {
        let config = Config::parse_mem("").unwrap();
        assert!(!config.layout.create_workspaces_by_index);

        let config = Config::parse_mem("layout { create-workspaces-by-index; }").unwrap();
        assert!(config.layout.create_workspaces_by_index);

        let config = Config::parse_mem(
            r#"
            layout { create-workspaces-by-index; }
            output "DP-1" {
                layout { create-workspaces-by-index false; }
            }
            "#,
        )
        .unwrap();
        assert!(config.layout.create_workspaces_by_index);
        let part = config.outputs.0[0].layout.as_ref().unwrap();
        assert_eq!(part.create_workspaces_by_index.map(|f| f.0), Some(false));

        // A monitor-level option: not allowed per workspace.
        assert!(
            Config::parse_mem(r#"workspace "a" { layout { create-workspaces-by-index; } }"#)
                .is_err()
        );
    }
}
