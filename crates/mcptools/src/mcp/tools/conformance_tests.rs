use std::collections::HashSet;

fn sample(tool: &str) -> serde_json::Value {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("contract_samples")
        .join(format!("{tool}.json"));
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("missing recorded sample for {tool}"));
    serde_json::from_str(&text).unwrap_or_else(|_| panic!("bad JSON sample for {tool}"))
}

fn roundtrip<T: serde::de::DeserializeOwned + serde::Serialize>(
    value: &serde_json::Value,
) -> serde_json::Value {
    let t: T = serde_json::from_value(value.clone()).expect("roundtrip deserialize");
    serde_json::to_value(&t).expect("roundtrip serialize")
}

fn roundtrip_by_tool(tool: &str, value: &serde_json::Value) -> serde_json::Value {
    match tool {
        "http_request" => roundtrip::<mcptools_core::http_request::Response>(value),
        "file_stat" => roundtrip::<mcptools_core::http_request::StatOutput>(value),
        "plan_close" => roundtrip::<mcptools_core::plan_store::CloseOutput>(value),
        "plan_write" => roundtrip::<mcptools_core::plan_store::WriteOutput>(value),
        "plan_url" => roundtrip::<mcptools_core::plan_store::UrlOutput>(value),
        "plan_diff" => roundtrip::<mcptools_core::plan_store::DiffOutput>(value),
        "mermaid_to_tldraw" => {
            roundtrip::<mcptools_core::mermaid_tldraw::MermaidToTldrawOutput>(value)
        }
        "plan_png" => roundtrip::<mcptools_core::plan_store::PngOutput>(value),
        "gateway_status" => roundtrip::<mcptools_core::gateway_login::StatusOutput>(value),
        "gateway_login" => roundtrip::<mcptools_core::gateway_login::LoginOutput>(value),
        "jira_status_list" => {
            roundtrip::<mcptools_core::atlassian::jira::status::StatusListOutput>(value)
        }
        "jira_search" => roundtrip::<mcptools_core::atlassian::jira::SearchOutput>(value),
        "confluence_search" => {
            roundtrip::<mcptools_core::atlassian::confluence::SearchOutput>(value)
        }
        "confluence_page_get" => {
            roundtrip::<mcptools_core::atlassian::confluence::GetPageOutput>(value)
        }
        "confluence_page_create" | "confluence_page_update" => {
            roundtrip::<mcptools_core::atlassian::confluence::WritePageOutput>(value)
        }
        "hn_read_item" => roundtrip::<mcptools_core::hn::PostOutput>(value),
        "hn_list_items" => roundtrip::<mcptools_core::hn::ListOutput>(value),
        "hn_search" => roundtrip::<mcptools_core::hn_search::HnSearchOutput>(value),
        "trace_get" => roundtrip::<mcptools_core::trace::Trace>(value),
        "trace_list" => roundtrip::<mcptools_core::trace::TraceListOutput>(value),
        "md_fetch" => roundtrip::<mcptools_core::md::FetchOutput>(value),
        "md_render" => roundtrip::<mcptools_core::md::RenderOutput>(value),
        "md_toc" => roundtrip::<crate::md::toc::TocOutput>(value),
        "jira_create" => roundtrip::<mcptools_core::atlassian::jira::TicketOutput>(value),
        "jira_get" => roundtrip::<mcptools_core::atlassian::jira::TicketOutput>(value),
        "jira_field_list" => {
            roundtrip::<mcptools_core::atlassian::jira::fields::FieldListOutput>(value)
        }
        "jira_update" => roundtrip::<mcptools_core::atlassian::jira::UpdateOutput>(value),
        "jira_transition_list" => {
            roundtrip::<mcptools_core::atlassian::jira::TransitionListOutput>(value)
        }
        "jira_link_list" => roundtrip::<mcptools_core::atlassian::jira::IssueLinkListOutput>(value),
        "jira_link_type_list" => {
            roundtrip::<mcptools_core::atlassian::jira::IssueLinkTypeListOutput>(value)
        }
        "jira_link_create" => {
            roundtrip::<mcptools_core::atlassian::jira::IssueLinkCreateOutput>(value)
        }
        "jira_link_delete" => {
            roundtrip::<mcptools_core::atlassian::jira::IssueLinkDeleteOutput>(value)
        }
        "jira_comment_add" => roundtrip::<mcptools_core::atlassian::jira::CommentOutput>(value),
        "jira_comment_list" => {
            roundtrip::<mcptools_core::atlassian::jira::CommentListOutput>(value)
        }
        "jira_comment_update" => roundtrip::<mcptools_core::atlassian::jira::CommentOutput>(value),
        "jira_comment_delete" => {
            roundtrip::<mcptools_core::atlassian::jira::CommentDeleteOutput>(value)
        }
        "jira_sprint_list" => roundtrip::<mcptools_core::atlassian::jira::SprintListOutput>(value),
        "jira_board_list" => roundtrip::<mcptools_core::atlassian::jira::BoardListOutput>(value),
        "jira_attachment_list" => {
            roundtrip::<mcptools_core::atlassian::jira::AttachmentListOutput>(value)
        }
        "jira_attachment_download" => {
            roundtrip::<mcptools_core::atlassian::jira::AttachmentDownloadOutput>(value)
        }
        "jira_attachment_upload" => {
            roundtrip::<mcptools_core::atlassian::jira::AttachmentListOutput>(value)
        }
        "jira_query_list" => roundtrip::<mcptools_core::atlassian::jira::QueryListOutput>(value),
        "jira_query_save" => roundtrip::<mcptools_core::atlassian::jira::QueryStatusOutput>(value),
        "jira_query_delete" => {
            roundtrip::<mcptools_core::atlassian::jira::QueryStatusOutput>(value)
        }
        "jira_query_load" => roundtrip::<mcptools_core::atlassian::jira::QueryLoadOutput>(value),
        "bitbucket_pr_list" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::PRListOutput>(value)
        }
        "bitbucket_pr_read" => roundtrip::<mcptools_core::atlassian::bitbucket::PROutput>(value),
        "bitbucket_pr_comment_add" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::PRCommentAddOutput>(value)
        }
        "bitbucket_pr_comment_list" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::PRCommentListOutput>(value)
        }
        "bitbucket_pr_comment_update" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::PRCommentItem>(value)
        }
        "bitbucket_pr_comment_delete" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::PRCommentDeleteOutput>(value)
        }
        "bitbucket_pr_comment_resolve" | "bitbucket_pr_comment_reopen" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::PRCommentThreadOutput>(value)
        }
        "bitbucket_pr_create" | "bitbucket_pr_update" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::PRCreateOutput>(value)
        }
        "bitbucket_workspace_list" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::WorkspaceListOutput>(value)
        }
        "bitbucket_repo_list" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::RepoListOutput>(value)
        }
        "bitbucket_repo_branches" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::BranchListOutput>(value)
        }
        "bitbucket_repo_branch_create" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::BranchItem>(value)
        }
        "bitbucket_repo_branch_delete" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::RepoBranchDeleteOutput>(value)
        }
        "bitbucket_deploy_key_list" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::DeployKeyListOutput>(value)
        }
        "bitbucket_deploy_key_add" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::DeployKeyAddOutput>(value)
        }
        "bitbucket_deploy_key_remove" => {
            roundtrip::<mcptools_core::atlassian::bitbucket::DeployKeyRemoveOutput>(value)
        }
        "ui_annotations_list" => {
            roundtrip::<mcptools_core::annotations::ListAnnotationsResponse>(value)
        }
        "ui_annotations_get" => roundtrip::<mcptools_core::annotations::DevAnnotation>(value),
        "ui_annotations_resolve" => roundtrip::<super::annotations::AnnotationResolveOutput>(value),
        "ui_annotations_clear" => roundtrip::<super::annotations::AnnotationClearOutput>(value),
        "pdf_toc" => roundtrip::<::pdf::DocumentTree>(value),
        "pdf_read" => roundtrip::<::pdf::SectionContent>(value),
        "pdf_peek" => roundtrip::<::pdf::PeekContent>(value),
        "pdf_images" => roundtrip::<super::pdf::PdfImagesOutput>(value),
        "pdf_image" => roundtrip::<super::pdf::PdfImageOutput>(value),
        "pdf_info" => roundtrip::<::pdf::DocumentMetadata>(value),
        "images_generate" => roundtrip::<crate::images::SavedOutput>(value),
        "images_edit" => roundtrip::<crate::images::SavedOutput>(value),
        "images_vary" => roundtrip::<crate::images::SavedOutput>(value),
        "linear_auth_status" => roundtrip::<mcptools_core::linear::Viewer>(value),
        "linear_issue_get" => roundtrip::<mcptools_core::linear::IssueGetOutput>(value),
        "linear_issue_delete" => roundtrip::<super::linear::IssueDeleteOutput>(value),
        "linear_issue_restore" => roundtrip::<mcptools_core::linear::RestoredIssue>(value),
        "linear_issue_list" => roundtrip::<mcptools_core::linear::IssueListOutput>(value),
        "linear_status_list" => roundtrip::<mcptools_core::linear::StatusListOutput>(value),
        "linear_issue_graph" => roundtrip::<mcptools_core::linear::IssueGraphOutput>(value),
        "linear_comment_list" => roundtrip::<mcptools_core::linear::CommentListOutput>(value),
        "linear_relation_list" => roundtrip::<mcptools_core::linear::RelationListOutput>(value),
        "linear_team_list" => roundtrip::<mcptools_core::linear::TeamListOutput>(value),
        "linear_team_get" => roundtrip::<mcptools_core::linear::Team>(value),
        "linear_project_list" => roundtrip::<mcptools_core::linear::ProjectListOutput>(value),
        "linear_initiative_list" => roundtrip::<mcptools_core::linear::InitiativeListOutput>(value),
        "linear_initiative_get" => roundtrip::<mcptools_core::linear::InitiativeGetOutput>(value),
        "linear_document_list" => roundtrip::<mcptools_core::linear::DocumentListOutput>(value),
        "linear_document_get" => roundtrip::<mcptools_core::linear::DocumentGetOutput>(value),
        "linear_document_create" => roundtrip::<mcptools_core::linear::DocumentCreateOutput>(value),
        "linear_document_update" => roundtrip::<mcptools_core::linear::DocumentUpdateOutput>(value),
        "linear_initiative_project_add" => {
            roundtrip::<mcptools_core::linear::InitiativeProjectAddOutput>(value)
        }
        "linear_project_status_list" => {
            roundtrip::<mcptools_core::linear::ProjectStatusListOutput>(value)
        }
        "linear_project_milestone_list" => {
            roundtrip::<mcptools_core::linear::ProjectMilestoneListOutput>(value)
        }
        "linear_project_milestone_create" | "linear_project_milestone_update" => {
            roundtrip::<mcptools_core::linear::ProjectMilestone>(value)
        }
        "linear_project_get" => roundtrip::<mcptools_core::linear::Project>(value),
        "linear_project_create" => roundtrip::<mcptools_core::linear::Project>(value),
        "linear_project_update" => roundtrip::<mcptools_core::linear::ProjectUpdateOutput>(value),
        "linear_project_update_list" => {
            roundtrip::<mcptools_core::linear::ProjectUpdateListOutput>(value)
        }
        "linear_project_update_create" => {
            roundtrip::<mcptools_core::linear::ProjectUpdateCreateOutput>(value)
        }
        "linear_user_list" => roundtrip::<mcptools_core::linear::UserListOutput>(value),
        "linear_state_list" => roundtrip::<mcptools_core::linear::StateListOutput>(value),
        "linear_label_list" => roundtrip::<mcptools_core::linear::LabelListOutput>(value),
        "linear_cycle_list" => roundtrip::<mcptools_core::linear::CycleListOutput>(value),
        "linear_issue_create" => roundtrip::<mcptools_core::linear::IssueMini>(value),
        "linear_issue_update" => roundtrip::<mcptools_core::linear::IssueMini>(value),
        "linear_comment_create" | "linear_comment_update" => {
            roundtrip::<mcptools_core::linear::Comment>(value)
        }
        "linear_comment_delete" => roundtrip::<mcptools_core::linear::CommentDeleteOutput>(value),
        "linear_relation_add" => roundtrip::<mcptools_core::linear::RelationAddOutput>(value),
        "linear_relation_remove" => roundtrip::<mcptools_core::linear::RelationRemoveOutput>(value),
        "work_status" => roundtrip::<mcptools_core::work_status::Report>(value),
        "work_status_snapshot_save" => roundtrip::<super::work_status::SnapshotSaveOutput>(value),
        "find_tools" => roundtrip::<super::find_tools::FindToolsOutput>(value),
        "execute" => roundtrip::<mcptools_core::sandbox::ExecuteOutput>(value),
        "call_tool" | "github_pr_view" => {
            roundtrip::<serde_json::Map<String, serde_json::Value>>(value)
        }
        _ => panic!("unknown tool in roundtrip_by_tool: {tool}"),
    }
}

fn strip_optional(
    schema: &serde_json::Value,
    root: &serde_json::Value,
    value: &serde_json::Value,
) -> serde_json::Value {
    strip_with_visited(schema, root, value, &mut HashSet::new())
}

fn strip_with_visited(
    schema: &serde_json::Value,
    root: &serde_json::Value,
    value: &serde_json::Value,
    visited: &mut HashSet<String>,
) -> serde_json::Value {
    let ref_str = schema
        .get("$ref")
        .and_then(|x| x.as_str())
        .map(str::to_string);
    let schema = if let Some(r) = &ref_str {
        if visited.contains(r) {
            return value.clone();
        }
        visited.insert(r.clone());
        resolve_ref(root, r)
    } else {
        schema
    };
    if let Some(aos) = schema
        .get("anyOf")
        .and_then(|a| a.as_array())
        .or_else(|| schema.get("oneOf").and_then(|a| a.as_array()))
    {
        for br in aos {
            let b = resolve_schema(br, root);
            if !is_nullish(b) {
                let res = strip_with_visited(b, root, value, visited);
                if let Some(r) = &ref_str {
                    visited.remove(r);
                }
                return res;
            }
        }
        if let Some(r) = &ref_str {
            visited.remove(r);
        }
        return value.clone();
    }
    let result = if let Some(map) = value.as_object() {
        let empty = serde_json::Map::new();
        let sobj = schema.as_object().unwrap_or(&empty);
        let required: HashSet<String> = sobj
            .get("required")
            .and_then(|r| r.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let props = sobj.get("properties").and_then(|p| p.as_object());
        let mut out = serde_json::Map::new();
        for (k, v) in map {
            if required.contains(k) {
                let ps = props
                    .and_then(|p| p.get(k))
                    .unwrap_or(&serde_json::Value::Null);
                let sv = strip_with_visited(ps, root, v, visited);
                out.insert(k.clone(), sv);
            }
        }
        serde_json::Value::Object(out)
    } else if let Some(arr) = value.as_array() {
        let it = schema.get("items").unwrap_or(&serde_json::Value::Null);
        let sarr = arr
            .iter()
            .map(|v| strip_with_visited(it, root, v, visited))
            .collect();
        serde_json::Value::Array(sarr)
    } else if let Some(any) = schema.get("anyOf").and_then(|a| a.as_array()) {
        for br in any {
            let b = resolve_schema(br, root);
            if !is_nullish(b) {
                let res = strip_with_visited(b, root, value, visited);
                if let Some(r) = &ref_str {
                    visited.remove(r);
                }
                return res;
            }
        }
        value.clone()
    } else if let Some(any) = schema.get("oneOf").and_then(|a| a.as_array()) {
        for br in any {
            let b = resolve_schema(br, root);
            if !is_nullish(b) {
                let res = strip_with_visited(b, root, value, visited);
                if let Some(r) = &ref_str {
                    visited.remove(r);
                }
                return res;
            }
        }
        value.clone()
    } else {
        value.clone()
    };
    if let Some(r) = &ref_str {
        visited.remove(r);
    }
    result
}

fn resolve_schema<'a>(
    s: &'a serde_json::Value,
    root: &'a serde_json::Value,
) -> &'a serde_json::Value {
    if let Some(r) = s.get("$ref").and_then(|x| x.as_str()) {
        resolve_ref(root, r)
    } else {
        s
    }
}

fn resolve_ref<'a>(root: &'a serde_json::Value, r: &str) -> &'a serde_json::Value {
    let mut cur = root;
    let p = r.strip_prefix("#/").unwrap_or(r);
    for part in p.split('/') {
        if part.is_empty() {
            continue;
        }
        if let Some(o) = cur.as_object() {
            if let Some(next) = o.get(part) {
                cur = next;
                continue;
            }
            if let Some(d) = o.get("$defs").or_else(|| o.get("definitions")) {
                if let Some(next) = d.get(part) {
                    cur = next;
                    continue;
                }
            }
        }
        break;
    }
    cur
}

fn is_nullish(s: &serde_json::Value) -> bool {
    match s.get("type") {
        Some(serde_json::Value::String(t)) if t == "null" => true,
        Some(serde_json::Value::Array(ts)) => ts.iter().any(|t| t.as_str() == Some("null")),
        _ => false,
    }
}

fn loose_nodes(schema: &serde_json::Value) -> Vec<String> {
    let mut paths = vec![];
    loose_collect(schema, schema, "", &mut HashSet::new(), &mut paths);
    paths
}

fn loose_collect(
    node: &serde_json::Value,
    root: &serde_json::Value,
    path: &str,
    visited: &mut HashSet<String>,
    paths: &mut Vec<String>,
) {
    let ref_str = node
        .get("$ref")
        .and_then(|x| x.as_str())
        .map(str::to_string);
    if let Some(r) = &ref_str {
        if visited.contains(r) {
            return;
        }
        visited.insert(r.clone());
        let res = resolve_ref(root, r);
        if is_loose(res) {
            let p = if path.is_empty() {
                "/".to_string()
            } else {
                path.to_string()
            };
            paths.push(p);
        }
        visited.remove(r);
        return;
    }
    if is_loose(node) {
        let p = if path.is_empty() {
            "/".to_string()
        } else {
            path.to_string()
        };
        paths.push(p);
    }
    if let Some(obj) = node.as_object() {
        if let Some(props) = obj.get("properties").and_then(|p| p.as_object()) {
            for (k, v) in props {
                let child = if path.is_empty() {
                    format!("/properties/{}", k)
                } else {
                    format!("{}/properties/{}", path, k)
                };
                loose_collect(v, root, &child, visited, paths);
            }
        }
        if let Some(items) = obj.get("items") {
            let child = if path.is_empty() {
                "/items".to_string()
            } else {
                format!("{}/items", path)
            };
            loose_collect(items, root, &child, visited, paths);
        }
        if let Some(pis) = obj.get("prefixItems").and_then(|p| p.as_array()) {
            for (i, item) in pis.iter().enumerate() {
                let child = if path.is_empty() {
                    format!("/prefixItems/{}", i)
                } else {
                    format!("{}/prefixItems/{}", path, i)
                };
                loose_collect(item, root, &child, visited, paths);
            }
        }
        if let Some(aos) = obj.get("anyOf").and_then(|a| a.as_array()) {
            for (i, ao) in aos.iter().enumerate() {
                let child = if path.is_empty() {
                    format!("/anyOf/{}", i)
                } else {
                    format!("{}/anyOf/{}", path, i)
                };
                loose_collect(ao, root, &child, visited, paths);
            }
        }
        if let Some(aos) = obj.get("oneOf").and_then(|a| a.as_array()) {
            for (i, ao) in aos.iter().enumerate() {
                let child = if path.is_empty() {
                    format!("/oneOf/{}", i)
                } else {
                    format!("{}/oneOf/{}", path, i)
                };
                loose_collect(ao, root, &child, visited, paths);
            }
        }
        if let Some(defs) = obj
            .get("$defs")
            .or_else(|| obj.get("definitions"))
            .and_then(|d| d.as_object())
        {
            for (k, dv) in defs {
                let child = format!("/$defs/{}", k);
                let dref = format!("#/$defs/{}", k);
                if visited.contains(&dref) {
                    continue;
                }
                visited.insert(dref.clone());
                loose_collect(dv, root, &child, visited, paths);
                visited.remove(&dref);
            }
        }
    }
}

fn is_loose(s: &serde_json::Value) -> bool {
    if s.as_bool() == Some(true) {
        return true;
    }
    if let Some(o) = s.as_object() {
        if o.is_empty() {
            return true;
        }
        !o.contains_key("type")
            && !o.contains_key("$ref")
            && !o.contains_key("anyOf")
            && !o.contains_key("oneOf")
            && !o.contains_key("enum")
    } else {
        false
    }
}

fn unreached(schema: &serde_json::Value, sample: &serde_json::Value) -> Vec<String> {
    let mut paths = vec![];
    unreached_collect(schema, schema, sample, "", &mut HashSet::new(), &mut paths);
    paths
}

fn unreached_collect(
    node: &serde_json::Value,
    root: &serde_json::Value,
    value: &serde_json::Value,
    path: &str,
    visited: &mut HashSet<String>,
    paths: &mut Vec<String>,
) {
    let ref_str = node
        .get("$ref")
        .and_then(|x| x.as_str())
        .map(str::to_string);
    if let Some(r) = &ref_str {
        if visited.contains(r) {
            return;
        }
        visited.insert(r.clone());
        let res = resolve_ref(root, r);
        unreached_collect(res, root, value, path, visited, paths);
        visited.remove(r);
        return;
    }
    if let Some(aos) = node.get("anyOf").and_then(|a| a.as_array()) {
        if value.is_null() {
            return;
        }
        for ao in aos {
            let b = resolve_schema(ao, root);
            if !is_nullish(b) {
                unreached_collect(b, root, value, path, visited, paths);
                break;
            }
        }
        return;
    }
    if let Some(aos) = node.get("oneOf").and_then(|a| a.as_array()) {
        if value.is_null() {
            return;
        }
        for ao in aos {
            let b = resolve_schema(ao, root);
            if !is_nullish(b) {
                unreached_collect(b, root, value, path, visited, paths);
                break;
            }
        }
        return;
    }
    if let Some(obj) = node.as_object() {
        if let Some(props) = obj.get("properties").and_then(|p| p.as_object()) {
            let empty = serde_json::Map::new();
            let map = value.as_object().unwrap_or(&empty);
            for (k, ps) in props {
                let child = if path.is_empty() {
                    format!("/properties/{}", k)
                } else {
                    format!("{}/properties/{}", path, k)
                };
                if let Some(v) = map.get(k) {
                    if v.is_null() {
                        paths.push(child);
                    } else {
                        unreached_collect(ps, root, v, &child, visited, paths);
                    }
                } else {
                    paths.push(child);
                }
            }
        }
        if let Some(it) = obj.get("items") {
            let child = if path.is_empty() {
                "/items".to_string()
            } else {
                format!("{}/items", path)
            };
            if let Some(arr) = value.as_array() {
                if arr.is_empty() {
                    paths.push(child);
                } else {
                    unreached_collect(it, root, &arr[0], &child, visited, paths);
                }
            } else {
                paths.push(child);
            }
        }
        if let Some(pis) = obj.get("prefixItems").and_then(|p| p.as_array()) {
            let empty: Vec<serde_json::Value> = vec![];
            let arr = value.as_array().unwrap_or(&empty);
            for (i, item) in pis.iter().enumerate() {
                let child = if path.is_empty() {
                    format!("/prefixItems/{}", i)
                } else {
                    format!("{}/prefixItems/{}", path, i)
                };
                if i < arr.len() && !arr[i].is_null() {
                    unreached_collect(item, root, &arr[i], &child, visited, paths);
                } else {
                    paths.push(child);
                }
            }
        }
    }
}

#[test]
fn samples_roundtrip_through_output_types() {
    for tool in super::registered_tools() {
        let name = &tool.name;
        let s = sample(name);
        let rt = roundtrip_by_tool(name, &s);
        assert_eq!(rt, s, "roundtrip mismatch for {name}");
    }
}

const PROJECTED_TOOLS: [&str; 5] = [
    "pdf_read",
    "md_fetch",
    "bitbucket_pr_read",
    "jira_search",
    "linear_issue_list",
];

#[test]
fn sparse_outputs_validate() {
    for tool in super::registered_tools() {
        let name = &tool.name;
        let s = sample(name);
        let schema = &tool.output_schema;
        let sparse = strip_optional(schema, schema, &s);
        let checked = if PROJECTED_TOOLS.contains(&name.as_str()) {
            sparse
        } else {
            roundtrip_by_tool(name, &sparse)
        };
        let validator = jsonschema::draft202012::new(schema)
            .unwrap_or_else(|e| panic!("invalid schema for {name}: {e}"));
        let mut errs = vec![];
        for e in validator.iter_errors(&checked) {
            let p = e.instance_path().as_str();
            let p = if p.is_empty() { "/" } else { p };
            errs.push(format!("{name}: {p}: {e}"));
        }
        assert!(errs.is_empty(), "sparse failed for {name}: {errs:?}");
    }
}

#[test]
fn output_schemas_have_no_any_nodes() {
    let mut bad = vec![];
    for tool in super::registered_tools() {
        let name = &tool.name;
        let schema = &tool.output_schema;
        let mut loose = loose_nodes(schema);
        if name.as_str() == "execute" {
            loose.retain(|path| path != "/properties/result");
        }
        if name.as_str() == "call_tool" {
            loose.clear();
        }
        if !loose.is_empty() {
            bad.push((name.to_string(), loose));
        }
    }
    assert!(bad.is_empty(), "loose nodes: {bad:?}");
}

#[test]
fn tool_schemas_have_no_boolean_subschemas() {
    let mut bad = vec![];
    for tool in super::registered_tools() {
        for (kind, schema) in [
            ("input", &tool.input_schema),
            ("output", &tool.output_schema),
        ] {
            let paths = mcptools_core::json_schema::boolean_subschema_paths(schema);
            if !paths.is_empty() {
                bad.push((tool.name.to_string(), kind, paths));
            }
        }
    }
    assert!(bad.is_empty(), "boolean subschemas: {bad:?}");
}

#[test]
fn samples_cover_their_schemas() {
    let mut bad = vec![];
    for tool in super::registered_tools() {
        let name = &tool.name;
        let s = sample(name);
        let schema = &tool.output_schema;
        let mut unre = unreached(schema, &s);
        if name == "jira_status_list" {
            unre.retain(|path| path != "/properties/nodes/items/properties/prRefs/items");
        }
        if !unre.is_empty() {
            bad.push((name.to_string(), unre));
        }
    }
    assert!(bad.is_empty(), "unreached paths: {bad:?}");
}

fn paths(list: &[&str]) -> Vec<String> {
    list.iter().map(|p| p.to_string()).collect()
}

fn text_matches_structured(result: &serde_json::Value) {
    let text = result["content"][0]["text"].as_str().expect("text body");
    let parsed: serde_json::Value = serde_json::from_str(text).expect("text parses as JSON");
    assert_eq!(parsed, result["structuredContent"]);
}

fn object_keys(value: &serde_json::Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("object value")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    keys
}

#[test]
fn fields_projection_linear_issue_list() {
    let projected = super::to_dual_result_projected(
        sample("linear_issue_list"),
        Some(&paths(&["nodes.identifier", "nodes.title", "pageInfo"])),
        "linear_issue_list",
    )
    .expect("known paths project");
    let structured = &projected["structuredContent"];
    let nodes = structured["nodes"].as_array().expect("nodes array");
    assert!(!nodes.is_empty());
    for node in nodes {
        assert_eq!(object_keys(node), ["identifier", "title"]);
    }
    assert!(structured.get("pageInfo").is_some());
    text_matches_structured(&projected);

    let priority_only = super::to_dual_result_projected(
        sample("linear_issue_list"),
        Some(&paths(&["nodes.priority"])),
        "linear_issue_list",
    )
    .expect("known paths project");
    let structured = &priority_only["structuredContent"];
    let nodes = structured["nodes"].as_array().expect("nodes array");
    assert!(!nodes.is_empty());
    for node in nodes {
        assert_eq!(object_keys(node), ["priority"]);
    }
    text_matches_structured(&priority_only);

    let err = super::to_dual_result_projected(
        sample("linear_issue_list"),
        Some(&paths(&["nodes.nope"])),
        "linear_issue_list",
    )
    .expect_err("unknown path fails");
    assert_eq!(err.code, -32602);
    assert_eq!(err.message, "Unknown field path: \"nodes.nope\"");
}

#[test]
fn fields_projection_jira_search() {
    let projected = super::to_dual_result_projected(
        sample("jira_search"),
        Some(&paths(&["issues.key", "total"])),
        "jira_search",
    )
    .expect("known paths project");
    let structured = &projected["structuredContent"];
    let issues = structured["issues"].as_array().expect("issues array");
    assert!(!issues.is_empty());
    assert_eq!(object_keys(&issues[0]), ["key"]);
    assert_eq!(issues[0]["key"], serde_json::json!("PROJ-1"));
    assert_eq!(structured["total"], serde_json::json!(1));
    assert!(structured.get("next_page_token").is_none());
    text_matches_structured(&projected);

    let err = super::to_dual_result_projected(
        sample("jira_search"),
        Some(&paths(&["issues.nope"])),
        "jira_search",
    )
    .expect_err("unknown path fails");
    assert_eq!(err.code, -32602);
    assert_eq!(err.message, "Unknown field path: \"issues.nope\"");
}

#[test]
fn fields_projection_md_fetch() {
    let projected = super::to_dual_result_projected(
        sample("md_fetch"),
        Some(&paths(&["title", "content"])),
        "md_fetch",
    )
    .expect("known paths project");
    let structured = &projected["structuredContent"];
    assert_eq!(object_keys(structured), ["content", "title"]);
    assert!(structured.get("url").is_none());
    assert!(structured.get("html_length").is_none());
    assert!(structured.get("fetch_time_ms").is_none());
    assert!(structured.get("pagination").is_none());
    text_matches_structured(&projected);
}

#[test]
fn fields_projection_bitbucket_pr_read() {
    let projected = super::to_dual_result_projected(
        sample("bitbucket_pr_read"),
        Some(&paths(&["id", "title", "state", "diff_content"])),
        "bitbucket_pr_read",
    )
    .expect("known paths project");
    let structured = &projected["structuredContent"];
    assert_eq!(
        object_keys(structured),
        ["diff_content", "id", "state", "title"]
    );
    assert!(structured.get("comments").is_none());
    assert!(structured.get("diffstat").is_none());
    text_matches_structured(&projected);
}

fn contains_required_key(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(map) => map
            .iter()
            .any(|(k, v)| k == "required" || contains_required_key(v)),
        serde_json::Value::Array(items) => items.iter().any(contains_required_key),
        _ => false,
    }
}

#[test]
fn fields_projection_covers_five_registered_tools() {
    let tools = super::registered_tools();
    for name in PROJECTED_TOOLS {
        let tool = tools
            .iter()
            .find(|t| t.name == name)
            .unwrap_or_else(|| panic!("missing tool {name}"));
        let fields = tool
            .input_schema
            .get("properties")
            .and_then(|p| p.get("fields"))
            .unwrap_or_else(|| panic!("{name}: missing fields property"));
        assert_eq!(fields.get("type").and_then(|t| t.as_str()), Some("array"));
        assert_eq!(
            fields
                .get("items")
                .and_then(|i| i.get("type"))
                .and_then(|t| t.as_str()),
            Some("string")
        );
        let required = tool
            .input_schema
            .get("required")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        assert!(
            !required.iter().any(|r| r.as_str() == Some("fields")),
            "{name}: fields is required"
        );
        assert!(
            tool.description.contains("fields"),
            "{name}: description lacks fields"
        );
        assert!(
            !contains_required_key(&tool.output_schema),
            "{name}: output schema keeps required"
        );
    }
}
