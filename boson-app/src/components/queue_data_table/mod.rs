mod columns;
mod fetcher;
mod filters;
mod mapper;

use std::collections::HashSet;

use boson_backend::{JobsTab, ShowMode};
use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use leptos_router::NavigateOptions;
use orbital::components::{EmptyState, MessageBar, MessageBarIntent};
use orbital::primitives::{
    DataTable, DataTableEmptyView, DataTableEvents, DataTableFeatures, DataTableHeaderChromeConfig,
    DataTableLoadingView, DataTableLocale, DataTableNoResultsView, DataTableSource,
    DataTableToolbarSlot, PagingMode,
};

use crate::components::{
    track_load_error, BosonDataTableShell, BosonDataTableSkeletonRows, LoadError, TableLoadError,
};

pub use columns::{failed_table_columns, FAILED_TABLE_COLUMNS};
use columns::{queue_table_columns, JOBS_TABLE_COLUMNS};
pub use fetcher::{build_jobs_fetcher, JobRows, QUEUE_TABLE_PAGE_SIZE};
pub use filters::{JobsFilters, JobsToolbar};

/// Jobs DataTable for the Active or Finished tab, with search, status, task and time
/// Selects, and Cancel.
#[component]
pub fn JobsDataTable(
    /// Which tab the table lists (Active or Finished).
    tab: JobsTab,
    /// Rows loaded so far, by job id; the fetcher fills it.
    rows: JobRows,
    /// Ids of jobs with a cancel in flight.
    cancel_pending: ReadSignal<HashSet<String>>,
    /// Called with a job id when its Cancel button is pressed.
    on_cancel: Callback<String>,
    /// Bump to reload the rows in place.
    #[prop(optional)]
    refresh_signal: Option<Signal<u32>>,
    /// Whose jobs come first.
    #[prop(optional)]
    show: ShowMode,
    /// Toolbar filters (from the URL).
    filters: Signal<JobsFilters>,
    /// Called with new filters when a toolbar Select changes; the page writes the URL.
    on_filters_change: Callback<JobsFilters>,
    /// Registered task names for the task Select.
    task_names: Signal<Vec<String>>,
) -> impl IntoView {
    let navigate = use_navigate();

    let on_row_click = Callback::new(move |(id,): (String,)| {
        navigate(
            &boson_backend::boson_runs_job_filter_path(&id),
            NavigateOptions::default(),
        );
    });

    let load_error: LoadError = RwSignal::new(None);
    let retry = RwSignal::new(0u32);
    let on_retry = Callback::new(move |()| retry.update(|n| *n += 1));
    let refresh = Signal::derive(move || {
        refresh_signal
            .map_or(0, |s| s.get())
            .wrapping_add(retry.get())
    });
    let data_source = DataTableSource::Server {
        fetcher: track_load_error(build_jobs_fetcher(tab, rows, show), load_error),
        page_size: QUEUE_TABLE_PAGE_SIZE,
    };

    let (empty_message, empty_description) = match tab {
        JobsTab::Finished => (
            "No finished jobs",
            "Jobs that succeed or are canceled show up here.",
        ),
        _ => (
            "Nothing waiting",
            "Every job has been picked up. Finished jobs are under Finished.",
        ),
    };

    let locale = DataTableLocale {
        quick_search_placeholder: "Search by job id".to_string(),
        ..DataTableLocale::default()
    };
    let table_filter = Signal::derive(move || Some(filters.get().to_table_filter(tab)));

    view! {
        <BosonDataTableShell data_testid="boson-jobs-data-table">
            <DataTable
                data_source=data_source
                paging=PagingMode::Paged
                flex=true
                features=DataTableFeatures::empty()
                columns=queue_table_columns(cancel_pending, on_cancel)
                sortable=false
                filter=table_filter
                locale=locale
                refresh_signal=refresh
                header_chrome=DataTableHeaderChromeConfig {
                    column_menu: false,
                    column_filter_button: false,
                    column_hide: false,
                    show_table_grid: true,
                }
                events=DataTableEvents {
                    on_row_click: Some(on_row_click),
                    ..Default::default()
                }
            >
                <DataTableToolbarSlot slot>
                    <JobsToolbar
                        tab=tab
                        filters=filters
                        on_change=on_filters_change
                        task_names=task_names
                    />
                </DataTableToolbarSlot>
                <DataTableLoadingView slot>
                    <BosonDataTableSkeletonRows columns=JOBS_TABLE_COLUMNS />
                </DataTableLoadingView>
                <DataTableEmptyView slot>
                    <TableLoadError error=load_error noun="jobs" on_retry=on_retry>
                        <EmptyState message=empty_message description=empty_description />
                    </TableLoadError>
                </DataTableEmptyView>
                <DataTableNoResultsView slot>
                    <TableLoadError error=load_error noun="jobs" on_retry=on_retry>
                        <MessageBar intent=MessageBarIntent::Info>
                            "No jobs match your search or filters."
                        </MessageBar>
                    </TableLoadError>
                </DataTableNoResultsView>
            </DataTable>
        </BosonDataTableShell>
    }
}
