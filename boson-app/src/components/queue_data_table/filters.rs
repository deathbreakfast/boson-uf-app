//! The Jobs page's toolbar filters, kept in the URL as `?status=&task=&pool=&from=`.

use boson_backend::{JobsTab, ShowMode};
use leptos::prelude::*;
use leptos_router::params::ParamsMap;
use orbital::components::SpacingSize;
use orbital::primitives::{
    use_data_table_table_state, DataTableFilter, DataTableQuickSearch, FilterLogic, FilterOperator,
    FilterRule, Flex, FlexAlign, FlexWrap, Select,
};
use orbital_data::DataValue;
use orbital_paging::{FilterLogicWire, FilterQuery, FilterRuleParam, PageRequest};

/// URL keys the filters own.
const KEYS: [&str; 4] = ["status", "task", "pool", "from"];

/// Toolbar filters on the Jobs page.
///
/// The task type page's "N waiting" link sets `task`, and the run page's queue link sets
/// `pool`. `from` is a time token (`1h`, `24h`, `7d`, `30d`); none means any time, so those
/// links show every job.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobsFilters {
    /// Job status key, or empty for every status in the tab. The Failed tab ignores it.
    pub status: String,
    /// Task name, or empty for any task.
    pub task: String,
    /// Queue (pool) name, or empty for any queue.
    pub pool: String,
    /// Start of the creation time range, or empty for any time.
    pub from: String,
}

impl JobsFilters {
    /// Filters from the URL query.
    pub fn from_query(query: &ParamsMap) -> Self {
        let get = |key: &str| query.get(key).unwrap_or_default();
        let from = get("from");
        Self {
            status: get("status"),
            task: get("task"),
            pool: get("pool"),
            from: if from == "any" { String::new() } else { from },
        }
    }

    /// Write the filters into `query`, leaving its other keys (`tab`, `show`) alone.
    pub fn write_query(&self, query: &mut ParamsMap) {
        for (key, value) in KEYS
            .into_iter()
            .zip([&self.status, &self.task, &self.pool, &self.from])
        {
            query.remove(key);
            if !value.is_empty() {
                query.insert(key, value.clone());
            }
        }
    }

    /// Filter rules as `(field, value)`, the status only on tabs that offer it.
    fn rules(&self, tab: JobsTab) -> Vec<(&'static str, String)> {
        let status = if tab == JobsTab::Failed {
            ""
        } else {
            self.status.as_str()
        };
        [
            ("status", status),
            ("task_name", self.task.as_str()),
            ("pool", self.pool.as_str()),
            (boson_backend::FROM_FIELD, self.from.as_str()),
        ]
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(field, value)| (field, value.to_string()))
        .collect()
    }

    /// Filter rules the table sends with every page request on `tab`.
    pub fn to_table_filter(&self, tab: JobsTab) -> DataTableFilter {
        DataTableFilter {
            items: self
                .rules(tab)
                .into_iter()
                .map(|(field, value)| FilterRule {
                    field: field.to_string(),
                    operator: FilterOperator::Is,
                    value: DataValue::Text(value),
                })
                .collect(),
            logic: FilterLogic::And,
        }
    }

    /// The request [`crate::server::count_jobs_by_tab`] counts the tabs for: these filters
    /// (without status, which belongs to one tab) and `show`.
    pub fn count_request(&self, show: ShowMode) -> PageRequest {
        let rule = |field: &str, value: String| FilterRuleParam {
            field: field.to_string(),
            operator: "is".to_string(),
            value: DataValue::Text(value),
        };
        let mut items: Vec<FilterRuleParam> = self
            .rules(JobsTab::Failed)
            .into_iter()
            .map(|(field, value)| rule(field, value))
            .collect();
        items.push(rule(boson_backend::SHOW_FIELD, show.key().to_string()));
        PageRequest {
            filter: Some(FilterQuery {
                items,
                logic: FilterLogicWire::And,
            }),
            ..PageRequest::default()
        }
    }
}

/// Status choices for a tab, as `(key, label)`; the Failed tab has none.
const fn status_options(tab: JobsTab) -> &'static [(&'static str, &'static str)] {
    match tab {
        JobsTab::Active => &[("queued", "Waiting"), ("running", "Running")],
        JobsTab::Finished => &[("success", "Succeeded"), ("canceled", "Canceled")],
        JobsTab::Failed => &[],
    }
}

/// Search, then the status (not on Failed), task and time Selects.
///
/// The Selects follow `filters` (the URL) and report changes to `on_change`; the page writes
/// the URL, and the table reloads its rows in place.
#[component]
pub fn JobsToolbar(
    /// Which tab the table lists; it decides the status choices.
    tab: JobsTab,
    /// Current filters (from the URL).
    filters: Signal<JobsFilters>,
    /// Called with new filters when a Select changes.
    on_change: Callback<JobsFilters>,
    /// Registered task names for the task Select.
    task_names: Signal<Vec<String>>,
) -> impl IntoView {
    let state = use_data_table_table_state();
    let initial = filters.get_untracked();
    let status = RwSignal::new(initial.status);
    let task = RwSignal::new(initial.task);
    let time = RwSignal::new(if initial.from.is_empty() {
        "any".to_string()
    } else {
        initial.from
    });

    // URL → Selects (back/forward, a link), and Selects → URL.
    Effect::new(move |_| {
        let f = filters.get();
        if status.get_untracked() != f.status {
            status.set(f.status.clone());
        }
        if task.get_untracked() != f.task {
            task.set(f.task.clone());
        }
        let key = if f.from.is_empty() { "any" } else { &f.from };
        if time.get_untracked() != key {
            time.set(key.to_string());
        }
    });
    Effect::new(move |_| {
        let time = time.get();
        let current = filters.get_untracked();
        let next = JobsFilters {
            status: status.get(),
            task: task.get(),
            from: if time == "any" { String::new() } else { time },
            ..current.clone()
        };
        if next != current {
            on_change.run(next);
        }
    });

    let statuses = status_options(tab);
    view! {
        <Flex wrap=FlexWrap::Wrap align=FlexAlign::Center gap=SpacingSize::Size80.flex_gap()>
            <DataTableQuickSearch state=state />
            {(!statuses.is_empty()).then(|| view! {
                <div data-testid="jobs-status-filter">
                    <Select bind=status>
                        <option value="">"Any status"</option>
                        {statuses
                            .iter()
                            .map(|(key, label)| view! { <option value=*key>{*label}</option> })
                            .collect_view()}
                    </Select>
                </div>
            })}
            <div data-testid="jobs-task-filter">
                <Select bind=task>
                    <option value="" prop:selected=move || task.with(String::is_empty)>
                        "Any task"
                    </option>
                    {move || {
                        // Keep a linked task selectable before (or without) the names list.
                        let mut names = task_names.get();
                        let linked = filters.with(|f| f.task.clone());
                        if !linked.is_empty() && !names.contains(&linked) {
                            names.insert(0, linked);
                        }
                        // Options are rebuilt in place when the names arrive, so each one says
                        // whether it's the chosen task; otherwise the choice lands on whatever
                        // option now sits where the linked task was.
                        names
                            .into_iter()
                            .map(|name| {
                                let label = name.clone();
                                let mine = name.clone();
                                view! {
                                    <option
                                        value=name
                                        prop:selected=move || task.with(|t| *t == mine)
                                    >
                                        {label}
                                    </option>
                                }
                            })
                            .collect_view()
                    }}
                </Select>
            </div>
            <div data-testid="jobs-time-filter">
                <Select bind=time>
                    <option value="any">"Any time"</option>
                    <option value="1h">"Last hour"</option>
                    <option value="24h">"Last 24 hours"</option>
                    <option value="7d">"Last 7 days"</option>
                    <option value="30d">"Last 30 days"</option>
                </Select>
            </div>
        </Flex>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(pairs: &[(&'static str, &str)]) -> ParamsMap {
        let mut q = ParamsMap::new();
        for (k, v) in pairs {
            q.insert(*k, (*v).to_string());
        }
        q
    }

    #[test]
    fn task_and_pool_links_become_filter_rules() {
        let filters =
            JobsFilters::from_query(&query(&[("task", "orders.sync"), ("pool", "global")]));
        let rules = filters.to_table_filter(JobsTab::Active).items;
        let fields: Vec<(&str, &DataValue)> =
            rules.iter().map(|r| (r.field.as_str(), &r.value)).collect();
        assert_eq!(
            fields,
            vec![
                ("task_name", &DataValue::Text("orders.sync".to_string())),
                ("pool", &DataValue::Text("global".to_string())),
            ]
        );
    }

    #[test]
    fn query_round_trips_and_keeps_tab_and_show() {
        let mut q = query(&[("tab", "finished"), ("show", "all"), ("status", "success")]);
        let filters = JobsFilters {
            status: "canceled".to_string(),
            task: "orders.sync".to_string(),
            pool: String::new(),
            from: "7d".to_string(),
        };
        filters.write_query(&mut q);
        assert_eq!(JobsFilters::from_query(&q), filters);
        assert_eq!(q.get("tab").as_deref(), Some("finished"));
        assert_eq!(q.get("show").as_deref(), Some("all"));
        assert_eq!(q.get("pool"), None);
    }

    #[test]
    fn any_time_and_failed_status_send_no_rule_sad() {
        let filters = JobsFilters::from_query(&query(&[("from", "any"), ("status", "queued")]));
        assert_eq!(filters.from, "");
        assert_eq!(filters.to_table_filter(JobsTab::Failed).items.len(), 0);
        let counted = filters
            .count_request(ShowMode::OnlyYours)
            .filter
            .unwrap()
            .items;
        assert_eq!(counted.len(), 1);
        assert_eq!(counted[0].field, boson_backend::SHOW_FIELD);
    }
}
