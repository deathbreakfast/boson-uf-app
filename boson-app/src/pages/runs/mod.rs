use crate::components::{
    boson_table_page_layout, BosonCardContent, ListHeader, OwnedKind, RunsDataTable, RunsFilters,
    RunsTableScope,
};
use crate::server::list_task_names;
use leptos::prelude::*;
use leptos::task::spawn_local_scoped;
use leptos_router::hooks::{use_navigate, use_query_map};
use leptos_router::NavigateOptions;
use orbital::components::{Caption1, Card, ContentContainer, SpacingSize, Tag, Title3};
use orbital::primitives::{Button, ButtonAppearance, ButtonSize, Flex, FlexAlign};

/// Registered task names for the task Select, loaded in the browser after hydration.
///
/// The Select works before they arrive, and a resource read outside a Suspense would stall
/// the server render.
pub(crate) fn use_task_names() -> Signal<Vec<String>> {
    let task_names = RwSignal::new(Vec::<String>::new());
    Effect::new(move |_| {
        spawn_local_scoped(async move {
            task_names.set(list_task_names().await.unwrap_or_default());
        });
    });
    task_names.into()
}

/// "Filtered by job: <id>" with Clear, when the page shows one job's runs.
#[component]
fn JobFilterChip(job_filter: Memo<Option<String>>) -> impl IntoView {
    let navigate = use_navigate();
    let navigate_store = StoredValue::new(navigate);
    view! {
                {move || job_filter.get().map(|job_id| {
                    view! {
                        <div data-testid="runs-job-filter-chip">
                            <Flex align=FlexAlign::Center gap=SpacingSize::Size80.flex_gap()>
                                <Caption1>"Filtered by job:"</Caption1>
                                <Tag>{job_id}</Tag>
                                <Button
                                    size=ButtonSize::Small
                                    appearance=ButtonAppearance::Subtle
                                    on_click=Callback::new({
                                        let nav = navigate_store.with_value(Clone::clone);
                                        move |_| {
                                            nav(crate::paths::RUNS, NavigateOptions::default());
                                        }
                                    })
                                >
                                    "Clear"
                                </Button>
                            </Flex>
                        </div>
                    }
                })}
    }
}

/// Run history index: paginated list of past runs across all tasks.
///
/// Status, task and time filters live in the URL (`?status=&task=&from=&to=`), so the dashboard
/// and other pages can link straight to a filtered list. Changing one reloads the rows in place.
#[component]
pub fn BosonRunsIndexPage() -> impl IntoView {
    let query = use_query_map();
    let navigate = use_navigate();
    let navigate_store = StoredValue::new(navigate);

    let job_filter = Memo::new(move |_| query.with(|q| q.get("job").filter(|s| !s.is_empty())));

    let scope = Memo::new(move |_| {
        job_filter
            .get()
            .map_or(RunsTableScope::All, RunsTableScope::ForJob)
    });

    let filters = Memo::new(move |_| {
        let scoped = job_filter.get().is_some();
        query.with(|q| {
            RunsFilters::from_query(
                q.get("status"),
                q.get("task"),
                q.get("from"),
                q.get("to"),
                q.get("show"),
                scoped,
            )
        })
    });

    let on_filters_change = Callback::new(move |next: RunsFilters| {
        let job = job_filter.get_untracked();
        let query = next.to_query(job.as_deref());
        let href = if query.is_empty() {
            crate::paths::RUNS.to_string()
        } else {
            format!("{}?{query}", crate::paths::RUNS)
        };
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
    });

    let task_names = use_task_names();
    let show = Signal::derive(move || filters.get().show);
    let on_show_change = Callback::new(move |mode| {
        on_filters_change.run(RunsFilters {
            show: mode,
            ..filters.get_untracked()
        });
    });

    let empty_description = Memo::new(move |_| {
        if job_filter.get().is_some() {
            "No runs found for the selected job."
        } else {
            "Run history will appear here when jobs execute."
        }
    });

    let (page_style, page_classes) = boson_table_page_layout();
    let fill_card_content_store = StoredValue::new(page_classes.card_content.clone());
    let fill_card_store = StoredValue::new(page_classes.card.clone());

    view! {
        <style>{page_style}</style>
        <ContentContainer class=page_classes.page data_testid="boson-runs">
            <Flex vertical=true gap=SpacingSize::Size240.flex_gap() class=page_classes.body>
                <Title3>"Runs"</Title3>
                <ListHeader kind=OwnedKind::TaskTypes mode=show on_change=on_show_change />

                <JobFilterChip job_filter=job_filter />

                // Rebuilt only when the job scope changes; filter changes reload rows in place.
                {move || {
                    let current_scope = scope.get();
                    let desc = empty_description.get();
                    view! {
                        <Card class=fill_card_store.with_value(Clone::clone)>
                            <BosonCardContent class=fill_card_content_store.with_value(Clone::clone)>
                                <RunsDataTable
                                    scope=current_scope
                                    filters=filters
                                    on_filters_change=on_filters_change
                                    task_names=task_names
                                    fill_height=true
                                    empty_description=desc
                                />
                            </BosonCardContent>
                        </Card>
                    }
                }}
            </Flex>
        </ContentContainer>
    }
}
