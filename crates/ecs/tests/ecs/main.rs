//! Tests of the ECS's public behaviour: storage, queries, change detection, hierarchy, signals,
//! ordering and reflection.

mod archetype_moves;
mod component_change_history;
mod component_lifecycle;
mod component_reflection;
mod component_registry;
mod deferred_callbacks;
mod entity_recycling;
mod entity_structure;
mod hierarchy;
mod lifecycle_signals;
mod missing_resources;
mod ordering;
mod query_results;
mod reflect_component;
mod required_external;
mod required_lifecycle;
mod resource_scope;
mod scene_component;
mod schedule_description;
mod signals;
mod storage;
mod validation_errors;
