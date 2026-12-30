use utoipa::OpenApi;

use crate::{adapters::events::*, api, domain, models::*, registry, slicer_profiles};

#[derive(OpenApi)]
#[openapi(
    info(title = "Stockroom API", version = "0.1.0", description = "Materials, stock and live machine management."),
    paths(
        api::health,
        api::list_materials, api::create_material, api::get_material, api::delete_material,
        api::list_stock, api::create_stock, api::get_stock, api::update_stock, api::delete_stock,
        api::list_machines, api::create_machine, api::get_machine, api::delete_machine, api::list_bays, api::assign_bay, api::send_command,
        api::list_jobs, api::create_job, api::get_job, api::material_check,
        api::list_profiles, api::create_profile, api::delete_profile, api::match_profiles,
        api::list_tokens, api::create_token, api::delete_token,
        registry::status, registry::sync, registry::import, registry::link, slicer_profiles::search, slicer_profiles::import,
    ),
    components(schemas(
        Material, NewMaterial, StockItem, NewStockItem, UpdateStockItem, Machine, NewMachine, MaterialBay, AssignBay, BayView, AssignedStock,
        Job, NewJob, Profile, NewProfile, ApiToken, NewToken, CreatedToken, api::Health, api::ProfileMatch, api::CommandRequest, api::CommandAccepted, crate::adapters::Command,
        registry::RegistryStatus, registry::RegistryMachine, registry::SnapshotInfo, registry::ImportReport, registry::Skipped, registry::LinkRequest, slicer_profiles::Candidate, slicer_profiles::SearchRequest, slicer_profiles::SlicerImportRequest,
        domain::PlannedMaterial, domain::MaterialCheckLine, domain::CheckStatus,
        // WebSocket payloads (documented here since OpenAPI has no WS construct): GET /ws/cockpit
        CockpitEvent, Telemetry, BayState, BayUnit, BaySlot, JobProgress, ConnectionEvent, MachineState, SlotState, ConnectionStatus, Temp,
    )),
    tags(
        (name = "inventory"), (name = "machines"), (name = "jobs"), (name = "profiles"), (name = "registry"),
        (name = "developer"), (name = "system")
    )
)]
pub struct ApiDoc;
