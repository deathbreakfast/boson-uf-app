//! Jobs: what's waiting and running (Active), what used every attempt (Failed), and what's
//! done (Finished). `/boson/queue` redirects here.
//!
//! Status, task, queue and time filters live in the URL (`?status=&task=&pool=&from=`), so the
//! task type page's "N waiting" link and the run page's queue link open a filtered list. Each
//! tab label carries its count under those filters.

mod cancel_dialog;
mod copy;
mod drop_dialog;
mod failed;
mod retry_dialog;

use std::collections::{HashMap, HashSet};

use boson_backend::JobsTab;
use leptos::prelude::*;
use leptos::task::spawn_local_scoped;
#[cfg(feature = "ssr")]
use leptos_router::components::Redirect;
use leptos_router::hooks::{use_navigate, use_query_map};
use leptos_router::NavigateOptions;
use orbital::components::{
    Caption1, Card, ContentContainer, MessageBar, MessageBarIntent, SpacingSize, Tab, TabList, Tag,
    Title3,
};
use orbital::primitives::{Button, ButtonAppearance, ButtonSize, Flex, FlexAlign};

use crate::components::{
    boson_table_page_layout, use_show_mode, BosonCardContent, JobsDataTable, JobsFilters,
    ListHeader, OwnedKind,
};
use crate::errors::{friendly_error, FriendlyError, FriendlyErrorBar};
use crate::live::{boson_job_event_is_status, boson_jobs_subscription, BosonJobsLiveSource};
use crate::pages::runs::use_task_names;
use crate::server::{cancel_job, count_jobs_by_tab, JobSummary, JobTabCounts};

use cancel_dialog::CancelJobDialog;
use copy::cancel_success;
use failed::FailedJobsPanel;

/// `/boson/queue`, the page's old address: sends people to Jobs.
///
/// The server render asks for a redirect (hosts that honor it answer with `Location`), and
/// the browser replaces the URL once the page hydrates, so the old address works either way.
#[component]
pub fn BosonQueueRedirect() -> impl IntoView {
    let navigate = use_navigate();
    Effect::new(move |_| {
        navigate(
            crate::paths::JOBS,
            NavigateOptions {
                replace: true,
                ..NavigateOptions::default()
            },
        );
    });
    #[cfg(feature = "ssr")]
    {
        view! { <Redirect path=crate::paths::JOBS /> }.into_any()
    }
    #[cfg(not(feature = "ssr"))]
    {
        ().into_any()
    }
}

/// The tab in the URL (`?tab=`), and the tab list's selection kept in step with it both ways.
///
/// Switching tabs keeps the other filters in the URL, except status.
fn use_jobs_tab() -> (Memo<JobsTab>, RwSignal<String>) {
    let query = use_query_map();
    let navigate = use_navigate();
    let navigate_store = StoredValue::new(navigate);

    let tab =
        Memo::new(move |_| JobsTab::from_key(&query.with(|q| q.get("tab").unwrap_or_default())));
    let selected_tab = RwSignal::new(tab.get_untracked().key().to_string());

    // URL → tab list (back/forward), and tab list → URL.
    Effect::new(move |_| {
        let key = tab.get().key().to_string();
        if selected_tab.get_untracked() != key {
            selected_tab.set(key);
        }
    });
    Effect::new(move |_| {
        let picked = JobsTab::from_key(&selected_tab.get());
        if picked != tab.get_untracked() {
            // Task, queue, time and Show carry over; status belongs to one tab, so it doesn't.
            let mut params = query.get_untracked();
            params.remove("tab");
            params.remove("status");
            if picked != JobsTab::Active {
                params.insert("tab", picked.key().to_string());
            }
            let href = format!("{}{}", crate::paths::JOBS, params.to_query_string());
            navigate_store.with_value(|nav| {
                nav(
                    &href,
                    NavigateOptions {
                        replace: true,
                        scroll: false,
                        ..NavigateOptions::default()
                    },
                );
            });
        }
    });

    (tab, selected_tab)
}

/// The toolbar filters in the URL, and a callback that writes new ones there (replacing the
/// history entry, keeping `tab` and `show`).
fn use_jobs_filters() -> (Memo<JobsFilters>, Callback<JobsFilters>) {
    let query = use_query_map();
    let navigate = use_navigate();
    let filters = Memo::new(move |_| query.with(JobsFilters::from_query));
    let on_change = Callback::new(move |next: JobsFilters| {
        let mut params = query.get_untracked();
        next.write_query(&mut params);
        navigate(
            &format!("{}{}", crate::paths::JOBS, params.to_query_string()),
            NavigateOptions {
                replace: true,
                scroll: false,
                ..NavigateOptions::default()
            },
        );
    });
    (filters, on_change)
}

/// Job counts for the tab labels, loaded in the browser after hydration and again whenever the
/// filters, Show or `refresh` change. A resource read outside a Suspense would stall the server
/// render, and the tabs work without counts.
fn use_tab_counts(
    filters: Memo<JobsFilters>,
    show: Memo<boson_backend::ShowMode>,
    refresh: RwSignal<u32>,
) -> RwSignal<JobTabCounts> {
    let counts = RwSignal::new(JobTabCounts::default());
    Effect::new(move |_| {
        let _ = refresh.get();
        let request = filters.get().count_request(show.get());
        spawn_local_scoped(async move {
            // Keep the last counts when a count fails; the table shows the error.
            if let Ok(next) = count_jobs_by_tab(request).await {
                counts.set(next);
            }
        });
    });
    counts
}

/// A tab label with its count when known: "Active (49)".
fn tab_label(name: &'static str, count: Option<u64>) -> String {
    count.map_or_else(|| name.to_string(), |n| format!("{name} ({n})"))
}

/// "Filtered by queue: <pool>" with Clear, when the URL names a queue (`?pool=`).
#[component]
fn PoolFilterChip(filters: Memo<JobsFilters>, on_change: Callback<JobsFilters>) -> impl IntoView {
    move || {
        let pool = filters.with(|f| f.pool.clone());
        (!pool.is_empty()).then(|| {
            view! {
                <div data-testid="jobs-pool-filter-chip">
                    <Flex align=FlexAlign::Center gap=SpacingSize::Size80.flex_gap()>
                        <Caption1>"Filtered by queue:"</Caption1>
                        <Tag>{pool}</Tag>
                        <Button
                            size=ButtonSize::Small
                            appearance=ButtonAppearance::Subtle
                            on_click=Callback::new(move |_| {
                                on_change.run(JobsFilters {
                                    pool: String::new(),
                                    ..filters.get_untracked()
                                });
                            })
                        >
                            "Clear"
                        </Button>
                    </Flex>
                </div>
            }
        })
    }
}

/// State and handlers for Cancel: the confirm dialog, the call, and its message.
#[derive(Clone, Copy)]
struct CancelFlow {
    pending: RwSignal<HashSet<String>>,
    open: RwSignal<bool>,
    job_id: RwSignal<Option<String>>,
    job: Signal<Option<JobSummary>>,
    success: RwSignal<Option<String>>,
    error: RwSignal<Option<FriendlyError>>,
    on_cancel: Callback<String>,
    on_confirm: Callback<()>,
}

fn cancel_flow(rows: RwSignal<HashMap<String, JobSummary>>, refresh: RwSignal<u32>) -> CancelFlow {
    let cancel_pending = RwSignal::new(HashSet::<String>::new());
    let cancel_open = RwSignal::new(false);
    let cancel_id = RwSignal::new(None::<String>);
    let cancel_success_message = RwSignal::new(None::<String>);
    let cancel_error = RwSignal::new(None::<FriendlyError>);
    let cancel_job_row = Signal::derive(move || {
        let id = cancel_id.get()?;
        rows.with(|map| map.get(&id).cloned())
    });

    let on_cancel = Callback::new(move |job_id: String| {
        if cancel_pending.get_untracked().contains(&job_id) {
            return;
        }
        cancel_id.set(Some(job_id));
        cancel_open.set(true);
    });

    let on_confirm_cancel = Callback::new(move |()| {
        let Some(job_id) = cancel_id.get_untracked() else {
            return;
        };
        let job = cancel_job_row.get_untracked();
        cancel_open.set(false);
        cancel_error.set(None);
        cancel_success_message.set(None);
        cancel_pending.update(|s| {
            s.insert(job_id.clone());
        });
        spawn_local_scoped(async move {
            match cancel_job(job_id.clone()).await {
                Ok(()) => cancel_success_message.set(Some(cancel_success(&job_id, job.as_ref()))),
                Err(e) => cancel_error.set(Some(friendly_error(&e))),
            }
            cancel_pending.update(|s| {
                s.remove(&job_id);
            });
            refresh.update(|n| *n += 1);
        });
    });

    CancelFlow {
        pending: cancel_pending,
        open: cancel_open,
        job_id: cancel_id,
        job: cancel_job_row,
        success: cancel_success_message,
        error: cancel_error,
        on_cancel,
        on_confirm: on_confirm_cancel,
    }
}

/// Jobs page: tabs for Active (the default), Failed and Finished, kept in `?tab=`.
///
/// Switching tabs swaps only the card below the tabs; the title, tabs and messages stay.
#[component]
pub fn BosonJobsPage() -> impl IntoView {
    let (tab, selected_tab) = use_jobs_tab();
    let (show, on_show_change) = use_show_mode();
    let (filters, on_filters_change) = use_jobs_filters();
    let filters_signal: Signal<JobsFilters> = filters.into();
    let task_names = use_task_names();

    let rows = RwSignal::new(HashMap::<String, JobSummary>::new());
    let refresh = RwSignal::new(0u32);
    let refresh_signal = Signal::derive(move || refresh.get());
    let live = boson_jobs_subscription();
    let counts = use_tab_counts(filters, show, refresh);

    Effect::new(move |_| {
        let _ = live.trigger.get();
        let Some(ev) = live.latest_event.get() else {
            return;
        };
        if boson_job_event_is_status(&ev) {
            refresh.update(|n| *n += 1);
        }
    });

    let CancelFlow {
        pending: cancel_pending,
        open: cancel_open,
        job_id: cancel_id,
        job: cancel_job_row,
        success: cancel_success_message,
        error: cancel_error,
        on_cancel,
        on_confirm: on_confirm_cancel,
    } = cancel_flow(rows, refresh);

    let (page_style, page_classes) = boson_table_page_layout();
    let card_class = StoredValue::new(page_classes.card.clone());
    let card_content_class = StoredValue::new(page_classes.card_content.clone());

    view! {
        <style>{page_style}</style>
        <BosonJobsLiveSource trigger=live.trigger latest_event=live.latest_event />
        <ContentContainer class=page_classes.page data_testid="boson-jobs">
            <Flex vertical=true gap=SpacingSize::Size240.flex_gap() class=page_classes.body>
                <Title3>"Jobs"</Title3>
                <div data-testid="jobs-tabs">
                    <TabList selected_value=selected_tab>
                        <Tab value="active">{move || tab_label("Active", counts.get().active)}</Tab>
                        <Tab value="failed">{move || tab_label("Failed", counts.get().failed)}</Tab>
                        <Tab value="finished">
                            {move || tab_label("Finished", counts.get().finished)}
                        </Tab>
                    </TabList>
                </div>
                {move || cancel_success_message.get().map(|message| view! {
                    <div data-testid="jobs-cancel-success">
                        <MessageBar intent=MessageBarIntent::Success>{message}</MessageBar>
                    </div>
                })}
                {move || cancel_error.get().map(|e| view! {
                    <FriendlyErrorBar error=e data_testid="jobs-cancel-error" />
                })}
                <ListHeader kind=OwnedKind::TaskTypes mode=show on_change=on_show_change />
                <PoolFilterChip filters=filters on_change=on_filters_change />

                // Rebuilt when the tab or Show changes (a new list from its first page).
                {move || match (tab.get(), show.get()) {
                    (JobsTab::Failed, mode) => view! {
                        <FailedJobsPanel
                            rows=rows
                            refresh=refresh
                            card_class=card_class.get_value()
                            card_content_class=card_content_class.get_value()
                            show=mode
                            filters=filters_signal
                            on_filters_change=on_filters_change
                            task_names=task_names
                        />
                    }
                    .into_any(),
                    (active_or_finished, mode) => view! {
                        <Card class=card_class.get_value()>
                            <BosonCardContent class=card_content_class.get_value()>
                                <JobsDataTable
                                    tab=active_or_finished
                                    rows=rows
                                    cancel_pending=cancel_pending.read_only()
                                    on_cancel=on_cancel
                                    refresh_signal=refresh_signal
                                    show=mode
                                    filters=filters_signal
                                    on_filters_change=on_filters_change
                                    task_names=task_names
                                />
                            </BosonCardContent>
                        </Card>
                    }
                    .into_any(),
                }}
            </Flex>
            <CancelJobDialog
                open=cancel_open
                job_id=cancel_id
                job=cancel_job_row
                on_confirm=on_confirm_cancel
            />
        </ContentContainer>
    }
}
