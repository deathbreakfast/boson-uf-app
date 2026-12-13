//! Per-resource access over Gauge for the Playwright host.
//!
//! Implements `uf_product::access::ResourceAccessBackend` for Boson task types and
//! queues. Every call runs as the session actor (`Higgs::from_request`); nothing
//! elevates to System. Gauge's own implementation of this backend will replace it once it
//! ships, so this one covers what the Boson pages and specs use: checks, the Access card
//! view, role changes, group search and access requests.

use std::collections::BTreeMap;

use boson_app::permissions::{
    BOSON_QUEUE, BOSON_QUEUE_KIND, BOSON_TASK_TYPE, BOSON_TASK_TYPE_KIND,
};
use gauge::resource_permissions::{
    owners_group_id, permission_name, permission_record_id, remove_principal, roles,
    set_principal_role, ResourceAction, ResourceKindDescriptor, ResourcePermissionError,
};
use gauge::types::{
    PermissionRequestCreateInput, PermissionRequestTargetKind, PrincipalKind as GaugeKind,
    PrincipalRefDto,
};
use uf_product::access::{
    AccessEntry, AccessError, AccessView, PrincipalKind, PrincipalRef, PrincipalResults, RequestId,
    ResourceAccessBackend, ResourceRef, Role,
};
use valence::Valence;

/// Gauge-backed access for Boson resources; `admin_group_id` reads as Default owner.
pub struct GaugeResourceAccess {
    admin_group_id: &'static str,
}

impl GaugeResourceAccess {
    pub const fn new(admin_group_id: &'static str) -> Self {
        Self { admin_group_id }
    }
}

fn backend_err(op: &str, e: impl std::fmt::Display) -> AccessError {
    AccessError::Backend {
        op: op.to_string(),
        message: e.to_string(),
    }
}

fn descriptor(resource: &ResourceRef) -> Result<ResourceKindDescriptor, AccessError> {
    match resource.kind.as_str() {
        BOSON_TASK_TYPE_KIND => Ok(BOSON_TASK_TYPE),
        BOSON_QUEUE_KIND => Ok(BOSON_QUEUE),
        other => Err(backend_err(
            "resolve resource kind",
            format!("unknown kind {other}"),
        )),
    }
}

fn action_of(name: &str) -> Option<ResourceAction> {
    match name {
        "View" => Some(ResourceAction::View),
        "Run" => Some(ResourceAction::Run),
        "Edit" => Some(ResourceAction::Edit),
        "Delete" => Some(ResourceAction::Delete),
        "Maintain" => Some(ResourceAction::Maintain),
        _ => None,
    }
}

fn to_gauge_role(role: &Role) -> Option<roles::Role> {
    match role {
        Role::View => Some(roles::Role::View),
        Role::Run => Some(roles::Role::Run),
        Role::ReadUnmasked => Some(roles::Role::ReadUnmasked),
        Role::Edit => Some(roles::Role::Edit),
        Role::Owner => Some(roles::Role::Owner),
        Role::Custom(_) => None,
    }
}

fn from_gauge_role(role: roles::Role) -> Role {
    match role {
        roles::Role::View => Role::View,
        roles::Role::Run => Role::Run,
        roles::Role::ReadUnmasked => Role::ReadUnmasked,
        roles::Role::Edit => Role::Edit,
        roles::Role::Owner => Role::Owner,
        roles::Role::Custom(actions) => Role::Custom(actions),
    }
}

fn role_from_grants(kind: ResourceKindDescriptor, grants: &[ResourceAction]) -> Option<Role> {
    if grants.is_empty() {
        return None;
    }
    Some(roles::role_of(kind, grants).map_or_else(
        || Role::Custom(grants.iter().map(|a| a.as_str().to_string()).collect()),
        from_gauge_role,
    ))
}

fn principal_from_dto(dto: &PrincipalRefDto) -> PrincipalRef {
    let kind = match dto.kind {
        GaugeKind::Group => PrincipalKind::Group,
        GaugeKind::ServiceUser => PrincipalKind::ServiceUser {
            owner: dto.owner_label.clone(),
        },
        _ => PrincipalKind::User,
    };
    PrincipalRef {
        kind,
        id: dto.id.clone(),
        label: dto.label.clone(),
    }
}

fn gauge_kind(principal: &PrincipalRef) -> GaugeKind {
    match principal.kind {
        PrincipalKind::User => GaugeKind::User,
        PrincipalKind::Group | PrincipalKind::Team { .. } => GaugeKind::Group,
        PrincipalKind::ServiceUser { .. } => GaugeKind::ServiceUser,
    }
}

fn map_role_err(resource: &ResourceRef, op: &str, e: ResourcePermissionError) -> AccessError {
    match e {
        ResourcePermissionError::LastOwner { .. } => AccessError::LastOwner {
            resource: resource.label_with_id(),
        },
        other => backend_err(op, other),
    }
}

/// The team rows the lab seeds as owners, added for readers Gauge shows no allow lists to, so
/// every list can name a team-owned row's owner. Gauge's own backend will answer this itself.
fn add_team_owner_rows(resource: &ResourceRef, entries: &mut Vec<AccessEntry>) {
    use crate::e2e_valence::{
        E2E_INVOICE_TASK_NAME, E2E_MEDIA_GROUP_ID, E2E_MEDIA_POOL, E2E_MEDIA_TASK_NAME,
        E2E_TEAM_GROUP_ID,
    };
    let team = match (resource.kind.as_str(), resource.id.as_str()) {
        (BOSON_TASK_TYPE_KIND, E2E_MEDIA_TASK_NAME) | (BOSON_QUEUE_KIND, E2E_MEDIA_POOL) => {
            (E2E_MEDIA_GROUP_ID, "Media platform")
        }
        (BOSON_TASK_TYPE_KIND, E2E_INVOICE_TASK_NAME) => (E2E_TEAM_GROUP_ID, "Billing engineering"),
        _ => return,
    };
    if entries
        .iter()
        .any(|e| e.principal.kind == PrincipalKind::Group && e.principal.id == team.0)
    {
        return;
    }
    entries.push(AccessEntry {
        principal: PrincipalRef {
            kind: PrincipalKind::Group,
            id: team.0.to_string(),
            label: team.1.to_string(),
        },
        role: Role::Edit,
        default_owner: false,
        umbrella: false,
    });
}

async fn session() -> Result<Valence, AccessError> {
    let ctx = higgs::Higgs::from_request()
        .await
        .map_err(|e| backend_err("read the session", e))?;
    ctx.valence().map_err(|e| backend_err("build Valence", e))
}

async fn actor_holds(
    v: &Valence,
    kind: ResourceKindDescriptor,
    resource: &ResourceRef,
    action: ResourceAction,
) -> Result<bool, AccessError> {
    let _caller = gauge::instrumentation::PermissionCheckCallerGuard::new("resource_access");
    gauge::service::actor_can(v, &permission_name(kind, &resource.id, action))
        .await
        .map_err(|e| backend_err("check access", e))
}

#[async_trait::async_trait]
impl ResourceAccessBackend for GaugeResourceAccess {
    async fn access(&self, resource: &ResourceRef) -> Result<AccessView, AccessError> {
        let kind = descriptor(resource)?;
        let v = session().await?;

        let mut held = Vec::new();
        for action in kind.actions {
            if actor_holds(&v, kind, resource, *action).await? {
                held.push(*action);
            }
        }

        // Grants per principal. Gauge fills the allow lists only for maintainers, so other
        // readers see their own role and an empty table.
        let owners = owners_group_id(kind, &resource.id);
        let mut grants: BTreeMap<String, (PrincipalRef, Vec<ResourceAction>, bool)> =
            BTreeMap::new();
        for action in kind.actions {
            let record = permission_record_id(kind, &resource.id, *action);
            let detail = gauge::service::get_permission_detail(&record, &v)
                .await
                .map_err(|e| backend_err("load access", e))?;
            for dto in detail.map(|d| d.allow_list).unwrap_or_default() {
                if dto.kind == GaugeKind::Group && dto.id == owners {
                    continue;
                }
                let principal = principal_from_dto(&dto);
                grants
                    .entry(principal.key())
                    .or_insert_with(|| (principal, Vec::new(), false))
                    .1
                    .push(*action);
            }
        }
        if let Some(group) = gauge::service::get_group_detail(&owners, &v)
            .await
            .map_err(|e| backend_err("load owners", e))?
        {
            for dto in group.owner_users.iter().chain(&group.members) {
                let principal = principal_from_dto(dto);
                grants
                    .entry(principal.key())
                    .or_insert_with(|| (principal, Vec::new(), false))
                    .2 = true;
            }
        }

        let entries = grants
            .into_values()
            .filter_map(|(principal, actions, owner)| {
                let role = if owner {
                    Role::Owner
                } else {
                    role_from_grants(kind, &actions)?
                };
                let default_owner =
                    principal.kind == PrincipalKind::Group && principal.id == self.admin_group_id;
                Some(AccessEntry {
                    principal,
                    role,
                    default_owner,
                    umbrella: false,
                })
            })
            .collect();

        let mut entries: Vec<AccessEntry> = entries;
        add_team_owner_rows(resource, &mut entries);
        Ok(AccessView {
            entries,
            roles: roles::Role::offered(kind)
                .into_iter()
                .map(from_gauge_role)
                .collect(),
            viewer_role: role_from_grants(kind, &held),
            can_maintain: held.contains(&ResourceAction::Maintain),
            pending_request: None,
        })
    }

    async fn set_role(
        &self,
        resource: &ResourceRef,
        principal: &PrincipalRef,
        role: Role,
    ) -> Result<(), AccessError> {
        let kind = descriptor(resource)?;
        let role = to_gauge_role(&role)
            .ok_or_else(|| backend_err("change access", "custom grants are changed in Gauge"))?;
        let v = session().await?;
        set_principal_role(
            &v,
            kind,
            &resource.id,
            (gauge_kind(principal), &principal.id),
            role,
        )
        .await
        .map_err(|e| map_role_err(resource, "change access", e))
    }

    async fn remove(
        &self,
        resource: &ResourceRef,
        principal: &PrincipalRef,
    ) -> Result<(), AccessError> {
        let kind = descriptor(resource)?;
        let v = session().await?;
        remove_principal(
            &v,
            kind,
            &resource.id,
            (gauge_kind(principal), &principal.id),
        )
        .await
        .map_err(|e| map_role_err(resource, "remove access", e))
    }

    async fn search_principals(&self, query: &str) -> Result<PrincipalResults, AccessError> {
        let v = session().await?;
        let groups = gauge::service::list_groups(&v, Some(query.to_string()))
            .await
            .map_err(|e| backend_err("search groups", e))?
            .into_iter()
            .map(|g| PrincipalRef {
                kind: PrincipalKind::Group,
                id: g.id,
                label: g.name,
            })
            .collect();
        Ok(PrincipalResults {
            teams: Vec::new(),
            groups,
            people: Vec::new(),
        })
    }

    async fn request(
        &self,
        resource: &ResourceRef,
        role: Role,
        reason: &str,
    ) -> Result<RequestId, AccessError> {
        let kind = descriptor(resource)?;
        let v = session().await?;
        let targets: Vec<(PermissionRequestTargetKind, String)> = if role == Role::Owner {
            vec![(
                PermissionRequestTargetKind::Group,
                owners_group_id(kind, &resource.id),
            )]
        } else {
            let wanted = to_gauge_role(&role)
                .and_then(|r| roles::grants_for(kind, &r))
                .ok_or_else(|| {
                    backend_err("request access", "this resource doesn't offer that role")
                })?;
            let mut targets = Vec::new();
            for action in wanted {
                if !actor_holds(&v, kind, resource, action).await? {
                    targets.push((
                        PermissionRequestTargetKind::Permission,
                        permission_record_id(kind, &resource.id, action),
                    ));
                }
            }
            targets
        };

        let mut first = None;
        for (target_kind, target_id) in targets {
            let row = gauge::service::create_permission_request(
                PermissionRequestCreateInput {
                    target_kind,
                    target_id,
                    reason: reason.to_string(),
                    on_behalf_of: None,
                },
                &v,
            )
            .await
            .map_err(|e| backend_err("send the request", e))?;
            first.get_or_insert(row.id);
        }
        first
            .map(RequestId)
            .ok_or_else(|| backend_err("send the request", "you already have this access"))
    }

    /// Resources of `kind` the session actor holds Can edit on, through themselves or a team.
    ///
    /// Gauge folds the admin group's default ownership into the same Edit grant, so a Boson
    /// admin (who sits in no team here) owns nothing for "yours first". `actor` is the session
    /// actor; like every call here this checks as the session.
    async fn owned_by(
        &self,
        _actor: &PrincipalRef,
        kind: &str,
    ) -> Result<Vec<String>, AccessError> {
        let descriptor = match kind {
            BOSON_TASK_TYPE_KIND => BOSON_TASK_TYPE,
            BOSON_QUEUE_KIND => BOSON_QUEUE,
            _ => return Ok(Vec::new()),
        };
        let v = session().await?;
        let admin = {
            let _caller =
                gauge::instrumentation::PermissionCheckCallerGuard::new("resource_access");
            gauge::service::actor_can(&v, "BosonAdmin")
                .await
                .map_err(|e| backend_err("check BosonAdmin", e))?
        };
        if admin {
            return Ok(Vec::new());
        }
        let mut owned = Vec::new();
        for id in crate::e2e_valence::known_resource_ids(kind) {
            let resource = ResourceRef::new(kind, id.clone());
            if actor_holds(&v, descriptor, &resource, ResourceAction::Edit).await? {
                owned.push(id);
            }
        }
        Ok(owned)
    }

    async fn can(&self, resource: &ResourceRef, action: &str) -> Result<bool, AccessError> {
        let kind = descriptor(resource)?;
        let Some(action) = action_of(action) else {
            return Ok(false);
        };
        if !kind.actions.contains(&action) {
            return Ok(false);
        }
        let v = session().await?;
        actor_holds(&v, kind, resource, action).await
    }
}
