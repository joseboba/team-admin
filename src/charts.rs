use time::{Date, Duration};

use crate::calendar::month_name;

const LINE_TOP: f64 = 14.0;
const LINE_BOTTOM: f64 = 30.0;
const LINE_LEFT: f64 = 44.0;
const LABEL_GAP: f64 = 15.0;

const BAR_TOP: f64 = 10.0;
const BAR_HEIGHT: f64 = 26.0;
const BAR_GAP: f64 = 16.0;
const BAR_LABEL_W: f64 = 150.0;
const BAR_PLOT_W: f64 = 360.0;

const COLUMN_LEFT: f64 = 36.0;
const COLUMN_TOP: f64 = 24.0;
const COLUMN_BOTTOM: f64 = 30.0;
const COLUMN_PLOT_W: f64 = 500.0;
const COLUMN_W: f64 = 44.0;

const GANTT_WIDTH: f64 = 960.0;
const GANTT_LABEL_W: f64 = 280.0;
const GANTT_AXIS_H: f64 = 30.0;
const GANTT_ROW_H: f64 = 36.0;
const GANTT_BAR_H: f64 = 14.0;
const GANTT_LABEL_CHARS: usize = 38;

pub fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

pub fn decimal(value: f64, places: usize) -> String {
    let text = format!("{:.*}", places, value.abs()).replace('.', ",");
    if value < 0.0 && text.chars().any(|c| c.is_ascii_digit() && c != '0') {
        format!("−{text}")
    } else {
        text
    }
}

pub fn amount(value: f64) -> String {
    let text = format!("{:.2}", value.abs());
    let text = text
        .trim_end_matches('0')
        .trim_end_matches('.')
        .replace('.', ",");
    if value < 0.0 && text != "0" {
        format!("−{text}")
    } else {
        text
    }
}

pub fn signed(value: f64, places: usize) -> String {
    let text = decimal(value, places);
    if value > 0.0 && text.chars().any(|c| c.is_ascii_digit() && c != '0') {
        format!("+{text}")
    } else {
        text
    }
}

pub fn nice_scale(max_value: f64, target_ticks: f64) -> (f64, f64) {
    let raw = (max_value.max(1.0) / target_ticks).max(1.0);
    let magnitude = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .map(|factor| factor * magnitude)
        .find(|step| *step >= raw)
        .unwrap_or(10.0 * magnitude);
    ((max_value / step).ceil().max(1.0) * step, step)
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let head: String = text.chars().take(max.saturating_sub(1)).collect();
        format!("{}…", head.trim_end())
    }
}

pub struct GridLine {
    pub pos: f64,
    pub text_pos: f64,
    pub label: String,
    pub strong: bool,
}

pub struct AxisLabel {
    pub x: f64,
    pub y: f64,
    pub text: String,
}

pub struct DataTable {
    pub head: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

pub struct LineSeries {
    pub name: String,
    pub class: &'static str,
    pub values: Vec<Option<f64>>,
    pub dashed: bool,
}

pub struct LineSpec {
    pub title: String,
    pub labels: Vec<String>,
    pub tips: Vec<String>,
    pub series: Vec<LineSeries>,
    pub max: f64,
    pub step: f64,
    pub unit: &'static str,
    pub places: usize,
    pub end_labels: bool,
    pub width: f64,
    pub height: f64,
}

pub struct PointMark {
    pub x: f64,
    pub y: f64,
}

pub struct EndLabel {
    pub x: f64,
    pub y: f64,
    pub text: String,
}

pub struct LinePath {
    pub class: &'static str,
    pub dashed: bool,
    pub segments: Vec<String>,
    pub marks: Vec<PointMark>,
    pub end_label: Option<EndLabel>,
}

pub struct HoverColumn {
    pub x: f64,
    pub band_x: f64,
    pub band_w: f64,
    pub title: String,
    pub tip: String,
}

pub struct LineChart {
    pub title: String,
    pub width: f64,
    pub height: f64,
    pub left: f64,
    pub tick_x: f64,
    pub plot_right: f64,
    pub top: f64,
    pub plot_bottom: f64,
    pub plot_h: f64,
    pub has_data: bool,
    pub grid: Vec<GridLine>,
    pub x_labels: Vec<AxisLabel>,
    pub lines: Vec<LinePath>,
    pub columns: Vec<HoverColumn>,
    pub table: DataTable,
}

fn spread_labels(mut labels: Vec<(usize, f64)>) -> Vec<(usize, f64)> {
    labels.sort_by(|a, b| a.1.total_cmp(&b.1));
    for position in 1..labels.len() {
        let floor = labels[position - 1].1 + LABEL_GAP;
        if labels[position].1 < floor {
            labels[position].1 = floor;
        }
    }
    labels
}

fn value_text(value: f64, places: usize, unit: &str) -> String {
    format!("{}{unit}", decimal(value, places))
}

pub fn line_chart(spec: LineSpec) -> LineChart {
    let right = if spec.end_labels { 132.0 } else { 24.0 };
    let plot_w = spec.width - LINE_LEFT - right;
    let plot_h = spec.height - LINE_TOP - LINE_BOTTOM;
    let count = spec.labels.len();
    let x_at = |index: usize| {
        if count <= 1 {
            LINE_LEFT + plot_w / 2.0
        } else {
            LINE_LEFT + plot_w * index as f64 / (count - 1) as f64
        }
    };
    let y_at = |value: f64| LINE_TOP + plot_h * (1.0 - value.clamp(0.0, spec.max) / spec.max);
    let steps = (spec.max / spec.step).round() as usize;
    let grid = (0..=steps)
        .map(|index| {
            let value = spec.step * index as f64;
            GridLine {
                pos: round1(y_at(value)),
                text_pos: round1(y_at(value) + 4.0),
                label: decimal(value, 0),
                strong: index == 0,
            }
        })
        .collect();
    let x_labels = spec
        .labels
        .iter()
        .enumerate()
        .map(|(index, text)| AxisLabel {
            x: round1(x_at(index)),
            y: round1(spec.height - 8.0),
            text: text.clone(),
        })
        .collect();

    let mut lines: Vec<LinePath> = Vec::new();
    let mut pending_labels: Vec<(usize, f64)> = Vec::new();
    for (position, series) in spec.series.iter().enumerate() {
        let mut segments: Vec<String> = Vec::new();
        let mut current: Vec<String> = Vec::new();
        let mut marks = Vec::new();
        let mut last: Option<(f64, f64, f64)> = None;
        for (index, value) in series.values.iter().enumerate() {
            match value {
                Some(value) => {
                    let (x, y) = (round1(x_at(index)), round1(y_at(*value)));
                    current.push(format!("{x},{y}"));
                    marks.push(PointMark { x, y });
                    last = Some((x, y, *value));
                }
                None => {
                    if !current.is_empty() {
                        segments.push(current.join(" "));
                        current.clear();
                    }
                }
            }
        }
        if !current.is_empty() {
            segments.push(current.join(" "));
        }
        let end_label = match (spec.end_labels, last) {
            (true, Some((x, y, value))) => {
                pending_labels.push((position, y + 4.0));
                Some(EndLabel {
                    x: x + 12.0,
                    y: y + 4.0,
                    text: format!(
                        "{} {}",
                        series.name,
                        value_text(value, spec.places, spec.unit)
                    ),
                })
            }
            _ => None,
        };
        lines.push(LinePath {
            class: series.class,
            dashed: series.dashed,
            segments,
            marks,
            end_label,
        });
    }
    for (position, y) in spread_labels(pending_labels) {
        if let Some(label) = lines[position].end_label.as_mut() {
            label.y = round1(y);
        }
    }

    let band = if count <= 1 {
        plot_w
    } else {
        plot_w / (count - 1) as f64
    };
    let columns = (0..count)
        .map(|index| {
            let x = x_at(index);
            let tip = spec
                .series
                .iter()
                .filter_map(|series| {
                    series.values[index].map(|value| {
                        format!(
                            "{} {}: {}",
                            series.class,
                            series.name,
                            value_text(value, spec.places, spec.unit)
                        )
                    })
                })
                .collect::<Vec<_>>()
                .join("\n");
            HoverColumn {
                x: round1(x),
                band_x: round1(x - band / 2.0),
                band_w: round1(band),
                title: spec.tips.get(index).cloned().unwrap_or_default(),
                tip,
            }
        })
        .collect();

    let mut head = vec!["Mes".to_string()];
    head.extend(spec.series.iter().map(|series| series.name.clone()));
    let rows = (0..count)
        .map(|index| {
            let mut row = vec![spec.tips.get(index).cloned().unwrap_or_default()];
            row.extend(spec.series.iter().map(|series| {
                series.values[index].map_or("Sin datos".to_string(), |value| {
                    value_text(value, spec.places, spec.unit)
                })
            }));
            row
        })
        .collect();

    LineChart {
        has_data: spec
            .series
            .iter()
            .any(|series| series.values.iter().any(Option::is_some)),
        title: spec.title,
        width: spec.width,
        height: spec.height,
        left: LINE_LEFT,
        tick_x: LINE_LEFT - 10.0,
        plot_right: round1(LINE_LEFT + plot_w),
        top: LINE_TOP,
        plot_bottom: round1(LINE_TOP + plot_h),
        plot_h: round1(plot_h),
        grid,
        x_labels,
        lines,
        columns,
        table: DataTable { head, rows },
    }
}

pub struct BarSpec {
    pub label: String,
    pub value: f64,
    pub class: &'static str,
    pub value_note: String,
    pub tip: String,
    pub cells: Vec<String>,
}

pub struct BarRow {
    pub label: String,
    pub label_x: f64,
    pub text_y: f64,
    pub path: Option<String>,
    pub class: &'static str,
    pub value_x: f64,
    pub value_text: String,
    pub tip_title: String,
    pub tip: String,
}

pub struct BarChart {
    pub title: String,
    pub width: f64,
    pub height: f64,
    pub plot_left: f64,
    pub grid_top: f64,
    pub grid_bottom: f64,
    pub tick_y: f64,
    pub has_data: bool,
    pub grid: Vec<GridLine>,
    pub rows: Vec<BarRow>,
    pub table: DataTable,
}

fn rounded_right(x: f64, y: f64, w: f64, h: f64) -> String {
    let r = 4f64.min(w).min(h / 2.0);
    format!(
        "M{x},{y}h{}a{r} {r} 0 0 1 {r} {r}v{}a{r} {r} 0 0 1 -{r} {r}h-{}z",
        round1(w - r),
        round1(h - 2.0 * r),
        round1(w - r)
    )
}

fn rounded_top(x: f64, y: f64, w: f64, h: f64) -> String {
    let r = 4f64.min(h).min(w / 2.0);
    format!(
        "M{x},{}V{}a{r} {r} 0 0 1 {r} -{r}h{}a{r} {r} 0 0 1 {r} {r}V{}z",
        round1(y + h),
        round1(y + r),
        round1(w - 2.0 * r),
        round1(y + h)
    )
}

pub fn bar_chart(title: &str, specs: Vec<BarSpec>, tip_title: &str, head: Vec<String>) -> BarChart {
    let max_value = specs.iter().map(|spec| spec.value).fold(0.0, f64::max);
    let (max, step) = nice_scale(max_value.max(3.0), 3.0);
    let count = specs.len();
    let plot_h = count as f64 * (BAR_HEIGHT + BAR_GAP) - BAR_GAP;
    let steps = (max / step).round() as usize;
    let grid = (0..=steps)
        .map(|index| {
            let value = step * index as f64;
            GridLine {
                pos: round1(BAR_LABEL_W + BAR_PLOT_W * value / max),
                text_pos: 0.0,
                label: decimal(value, 0),
                strong: index == 0,
            }
        })
        .collect();
    let rows = specs
        .iter()
        .enumerate()
        .map(|(index, spec)| {
            let y = BAR_TOP + index as f64 * (BAR_HEIGHT + BAR_GAP);
            let w = BAR_PLOT_W * spec.value / max;
            BarRow {
                label: spec.label.clone(),
                label_x: BAR_LABEL_W - 12.0,
                text_y: round1(y + BAR_HEIGHT / 2.0 + 4.0),
                path: (spec.value > 0.0)
                    .then(|| rounded_right(BAR_LABEL_W, round1(y), round1(w), BAR_HEIGHT)),
                class: spec.class,
                value_x: round1(BAR_LABEL_W + w + 8.0),
                value_text: spec.value_note.clone(),
                tip_title: tip_title.replace("{}", &spec.label),
                tip: format!("{} {}", spec.class, spec.tip),
            }
        })
        .collect();
    let table_rows = specs.iter().map(|spec| spec.cells.clone()).collect();
    BarChart {
        title: title.to_string(),
        width: BAR_LABEL_W + BAR_PLOT_W + 50.0,
        height: round1(BAR_TOP + plot_h + 34.0),
        plot_left: BAR_LABEL_W,
        grid_top: BAR_TOP - 4.0,
        grid_bottom: round1(BAR_TOP + plot_h + 4.0),
        tick_y: round1(BAR_TOP + plot_h + 18.0),
        has_data: max_value > 0.0,
        grid,
        rows,
        table: DataTable {
            head,
            rows: table_rows,
        },
    }
}

pub struct ColumnSpec {
    pub label: String,
    pub tip_title: String,
    pub base: f64,
    pub top: f64,
    pub note: Option<String>,
    pub tip: String,
    pub cells: Vec<String>,
}

pub struct StackColumn {
    pub label: String,
    pub label_x: f64,
    pub base: Option<Rect>,
    pub top_path: Option<String>,
    pub note: Option<String>,
    pub note_y: f64,
    pub hit_x: f64,
    pub hit_w: f64,
    pub tip_title: String,
    pub tip: String,
}

pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub struct StackedChart {
    pub title: String,
    pub width: f64,
    pub height: f64,
    pub plot_left: f64,
    pub tick_x: f64,
    pub plot_right: f64,
    pub label_y: f64,
    pub hit_y: f64,
    pub hit_h: f64,
    pub has_data: bool,
    pub grid: Vec<GridLine>,
    pub columns: Vec<StackColumn>,
    pub table: DataTable,
}

pub fn stacked_chart(title: &str, specs: Vec<ColumnSpec>, head: Vec<String>) -> StackedChart {
    let height = 250.0;
    let plot_h = height - COLUMN_TOP - COLUMN_BOTTOM;
    let max_total = specs
        .iter()
        .map(|spec| spec.base + spec.top)
        .fold(0.0, f64::max);
    let (max, step) = nice_scale(max_total, 3.0);
    let y_at = |value: f64| COLUMN_TOP + plot_h * (1.0 - value / max);
    let floor = COLUMN_TOP + plot_h;
    let steps = (max / step).round() as usize;
    let grid = (0..=steps)
        .map(|index| {
            let value = step * index as f64;
            GridLine {
                pos: round1(y_at(value)),
                text_pos: round1(y_at(value) + 4.0),
                label: decimal(value, 0),
                strong: index == 0,
            }
        })
        .collect();
    let slot = COLUMN_PLOT_W / specs.len().max(1) as f64;
    let columns = specs
        .iter()
        .enumerate()
        .map(|(index, spec)| {
            let x = COLUMN_LEFT + slot * index as f64 + (slot - COLUMN_W) / 2.0;
            let base_y = y_at(spec.base);
            let top_y = y_at(spec.base + spec.top);
            StackColumn {
                label: spec.label.clone(),
                label_x: round1(x + COLUMN_W / 2.0),
                base: (spec.base > 0.0).then(|| Rect {
                    x: round1(x),
                    y: round1(base_y),
                    w: COLUMN_W,
                    h: round1(floor - base_y),
                }),
                top_path: (spec.top > 0.0).then(|| {
                    rounded_top(
                        round1(x),
                        round1(top_y),
                        COLUMN_W,
                        round1(base_y - top_y - 2.0).max(1.0),
                    )
                }),
                note: spec.note.clone(),
                note_y: round1(top_y.min(base_y) - 8.0),
                hit_x: round1(COLUMN_LEFT + slot * index as f64),
                hit_w: round1(slot),
                tip_title: spec.tip_title.clone(),
                tip: spec.tip.clone(),
            }
        })
        .collect();
    StackedChart {
        title: title.to_string(),
        width: COLUMN_LEFT + COLUMN_PLOT_W + 24.0,
        height,
        plot_left: COLUMN_LEFT,
        tick_x: COLUMN_LEFT - 8.0,
        plot_right: COLUMN_LEFT + COLUMN_PLOT_W,
        label_y: height - 8.0,
        hit_y: COLUMN_TOP,
        hit_h: plot_h,
        has_data: max_total > 0.0,
        grid,
        columns,
        table: DataTable {
            head,
            rows: specs.into_iter().map(|spec| spec.cells).collect(),
        },
    }
}

pub struct TrackBar {
    pub fill: f64,
    pub mark: Option<f64>,
}

pub const TRACK_WIDTH: f64 = 120.0;

pub fn track(value: f64, reference: Option<f64>, scale: f64) -> TrackBar {
    let at = |amount: f64| round1(TRACK_WIDTH * (amount / scale).clamp(0.0, 1.0));
    TrackBar {
        fill: at(value),
        mark: reference.map(at),
    }
}

pub struct GanttSpec {
    pub label: String,
    pub href: String,
    pub start: Option<Date>,
    pub dev_end: Option<Date>,
    pub qa_end: Option<Date>,
    pub marker: Option<Date>,
    pub tone: &'static str,
    pub tip: String,
}

pub struct GanttBar {
    pub label: String,
    pub full_label: String,
    pub href: String,
    pub text_y: f64,
    pub band_y: f64,
    pub dev: Option<Rect>,
    pub qa: Option<Rect>,
    pub marker: Option<String>,
    pub tone: &'static str,
    pub tip: String,
}

pub struct Gantt {
    pub width: f64,
    pub height: f64,
    pub label_w: f64,
    pub months: Vec<AxisLabel>,
    pub month_lines: Vec<f64>,
    pub today_x: Option<f64>,
    pub bars: Vec<GanttBar>,
}

pub fn first_of_month(date: Date) -> Date {
    date.replace_day(1).unwrap_or(date)
}

fn next_month(date: Date) -> Date {
    let first = first_of_month(date);
    first + Duration::days(i64::from(first.month().length(first.year())))
}

pub fn gantt_range(specs: &[GanttSpec], today: Date) -> (Date, Date) {
    let dates: Vec<Date> = specs
        .iter()
        .flat_map(|spec| [spec.start, spec.dev_end, spec.qa_end, spec.marker])
        .flatten()
        .chain(std::iter::once(today))
        .collect();
    let first = dates.iter().min().copied().unwrap_or(today);
    let last = dates.iter().max().copied().unwrap_or(today);
    (first_of_month(first), next_month(last))
}

pub fn gantt_x(date: Date, from: Date, to: Date) -> f64 {
    let span = (to - from).whole_days().max(1) as f64;
    let offset = (date - from).whole_days() as f64;
    round1(GANTT_LABEL_W + (GANTT_WIDTH - GANTT_LABEL_W - 12.0) * offset / span)
}

pub fn gantt(specs: &[GanttSpec], from: Date, to: Date, today: Date) -> Gantt {
    let mut months = Vec::new();
    let mut month_lines = Vec::new();
    let mut cursor = from;
    while cursor < to {
        let x = gantt_x(cursor, from, to);
        let mut text = month_name(cursor)[..3].to_string();
        if let Some(first) = text.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        if cursor == from || cursor.month() == time::Month::January {
            text = format!("{text} {}", cursor.year());
        }
        months.push(AxisLabel {
            x: x + 4.0,
            y: 18.0,
            text,
        });
        month_lines.push(x);
        cursor = next_month(cursor);
    }
    let bars = specs
        .iter()
        .enumerate()
        .map(|(index, spec)| {
            let band_y = GANTT_AXIS_H + index as f64 * GANTT_ROW_H;
            let center = band_y + GANTT_ROW_H / 2.0;
            let bar_y = round1(center - GANTT_BAR_H / 2.0);
            let rect = |a: Date, b: Date| Rect {
                x: gantt_x(a, from, to),
                y: bar_y,
                w: round1((gantt_x(b, from, to) - gantt_x(a, from, to)).max(3.0)),
                h: GANTT_BAR_H,
            };
            let dev = spec.start.zip(spec.dev_end).map(|(a, b)| rect(a, b));
            let qa_start = spec.dev_end.or(spec.start);
            let qa = qa_start.zip(spec.qa_end).map(|(a, b)| rect(a, b));
            let marker = spec.marker.map(|date| {
                let x = gantt_x(date, from, to);
                format!("M{x},{}l8 8l-8 8l-8 -8z", round1(center - 8.0))
            });
            GanttBar {
                label: truncate(&spec.label, GANTT_LABEL_CHARS),
                full_label: spec.label.clone(),
                href: spec.href.clone(),
                text_y: round1(center + 4.0),
                band_y,
                dev,
                qa,
                marker,
                tone: spec.tone,
                tip: spec.tip.clone(),
            }
        })
        .collect();
    Gantt {
        width: GANTT_WIDTH,
        height: GANTT_AXIS_H + specs.len() as f64 * GANTT_ROW_H + 8.0,
        label_w: GANTT_LABEL_W,
        months,
        month_lines,
        today_x: (today >= from && today < to).then(|| gantt_x(today, from, to)),
        bars,
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    fn spec(values: Vec<Option<f64>>, end_labels: bool) -> LineSpec {
        let count = values.len();
        LineSpec {
            title: "t".to_string(),
            labels: (0..count).map(|index| format!("m{index}")).collect(),
            tips: (0..count).map(|index| format!("Mes {index}")).collect(),
            series: vec![LineSeries {
                name: "A".to_string(),
                class: "s1",
                values,
                dashed: false,
            }],
            max: 100.0,
            step: 25.0,
            unit: " %",
            places: 0,
            end_labels,
            width: 760.0,
            height: 270.0,
        }
    }

    #[test]
    fn decimals_use_a_comma_and_a_true_minus() {
        assert_eq!(decimal(1.44, 1), "1,4");
        assert_eq!(decimal(-0.6, 1), "−0,6");
        assert_eq!(decimal(-0.04, 1), "0,0");
        assert_eq!(signed(1.4, 1), "+1,4");
        assert_eq!(signed(0.0, 1), "0,0");
    }

    #[test]
    fn amounts_drop_trailing_zeros() {
        assert_eq!(amount(5.0), "5");
        assert_eq!(amount(5.5), "5,5");
        assert_eq!(amount(11.75), "11,75");
        assert_eq!(amount(0.0), "0");
    }

    #[test]
    fn nice_scale_picks_round_steps() {
        assert_eq!(nice_scale(63.0, 3.0), (75.0, 25.0));
        assert_eq!(nice_scale(3.0, 3.0), (3.0, 1.0));
        assert_eq!(nice_scale(12.0, 3.0), (15.0, 5.0));
    }

    #[test]
    fn line_heights_are_proportional_and_the_axis_is_the_floor() {
        let chart = line_chart(spec(vec![Some(0.0), Some(50.0), Some(100.0)], false));
        let ys: Vec<f64> = chart.lines[0].marks.iter().map(|mark| mark.y).collect();
        assert_eq!(ys[0], chart.plot_bottom);
        assert_eq!(ys[2], chart.top);
        assert_eq!(ys[1], round1((chart.plot_bottom + chart.top) / 2.0));
        assert_eq!(chart.grid.len(), 5);
        assert!(chart.grid[0].strong);
    }

    #[test]
    fn a_missing_month_splits_the_line_and_keeps_the_table_row() {
        let chart = line_chart(spec(vec![Some(10.0), None, Some(30.0)], false));
        assert_eq!(chart.lines[0].segments.len(), 2);
        assert_eq!(chart.lines[0].marks.len(), 2);
        assert_eq!(chart.table.rows[1][1], "Sin datos");
        assert!(chart.has_data);
        assert!(!line_chart(spec(vec![None, None], false)).has_data);
    }

    #[test]
    fn end_labels_never_overlap() {
        let mut two = spec(vec![Some(80.0), Some(83.0)], true);
        two.series.push(LineSeries {
            name: "B".to_string(),
            class: "s2",
            values: vec![Some(80.0), Some(84.0)],
            dashed: false,
        });
        let chart = line_chart(two);
        let a = chart.lines[0].end_label.as_ref().unwrap().y;
        let b = chart.lines[1].end_label.as_ref().unwrap().y;
        assert!((a - b).abs() >= LABEL_GAP);
        assert_eq!(chart.columns.len(), 2);
        assert!(chart.columns[1].tip.contains("s1 A: 83 %"));
    }

    #[test]
    fn a_single_point_is_centred() {
        let chart = line_chart(spec(vec![Some(40.0)], false));
        let mark = &chart.lines[0].marks[0];
        assert_eq!(mark.x, round1((chart.left + chart.plot_right) / 2.0));
    }

    #[test]
    fn bars_scale_with_the_largest_value_and_skip_zero_rows() {
        let specs = vec![
            BarSpec {
                label: "Alcance".to_string(),
                value: 2.0,
                class: "s1",
                value_note: "2".to_string(),
                tip: "2 cambios".to_string(),
                cells: vec!["Alcance".to_string(), "2".to_string()],
            },
            BarSpec {
                label: "Bug".to_string(),
                value: 0.0,
                class: "s1",
                value_note: "0".to_string(),
                tip: String::new(),
                cells: vec!["Bug".to_string(), "0".to_string()],
            },
        ];
        let chart = bar_chart("t", specs, "{}", vec!["Motivo".to_string()]);
        assert!(chart.rows[0].path.is_some());
        assert!(chart.rows[1].path.is_none());
        assert!(chart.has_data);
        assert_eq!(chart.grid.last().unwrap().label, "3");
    }

    #[test]
    fn stacked_columns_put_the_second_segment_above_the_first() {
        let specs = vec![
            ColumnSpec {
                label: "Dic".to_string(),
                tip_title: "Diciembre".to_string(),
                base: 52.0,
                top: 11.0,
                note: Some("1 hito".to_string()),
                tip: String::new(),
                cells: vec![],
            },
            ColumnSpec {
                label: "Ene".to_string(),
                tip_title: "Enero".to_string(),
                base: 0.0,
                top: 0.0,
                note: None,
                tip: String::new(),
                cells: vec![],
            },
        ];
        let chart = stacked_chart("t", specs, vec![]);
        let first = &chart.columns[0];
        let base = first.base.as_ref().unwrap();
        assert!(first.top_path.is_some());
        assert!(first.note_y < base.y);
        assert!(chart.columns[1].base.is_none());
        assert!(chart.columns[1].top_path.is_none());
        assert!(chart.has_data);
    }

    #[test]
    fn track_clamps_and_marks_the_reference() {
        let bar = track(0.75, Some(0.5), 1.5);
        assert_eq!(bar.fill, 60.0);
        assert_eq!(bar.mark, Some(40.0));
        assert_eq!(track(9.0, None, 1.5).fill, TRACK_WIDTH);
    }

    fn row(start: Option<Date>, dev_end: Option<Date>, qa_end: Option<Date>) -> GanttSpec {
        GanttSpec {
            label: "Hito".to_string(),
            href: "/roadmap/milestones/1".to_string(),
            start,
            dev_end,
            qa_end,
            marker: None,
            tone: "ok",
            tip: String::new(),
        }
    }

    #[test]
    fn gantt_x_maps_the_range_onto_the_plot() {
        let from = date!(2027 - 01 - 01);
        let to = date!(2027 - 02 - 01);
        assert_eq!(gantt_x(from, from, to), GANTT_LABEL_W);
        assert_eq!(gantt_x(to, from, to), GANTT_WIDTH - 12.0);
        let middle = gantt_x(date!(2027 - 01 - 16), from, to);
        assert!(middle > GANTT_LABEL_W && middle < GANTT_WIDTH - 12.0);
    }

    #[test]
    fn gantt_range_covers_every_date_and_today_by_whole_months() {
        let rows = vec![row(
            Some(date!(2026 - 10 - 14)),
            Some(date!(2027 - 01 - 16)),
            Some(date!(2027 - 01 - 20)),
        )];
        let (from, to) = gantt_range(&rows, date!(2026 - 12 - 19));
        assert_eq!(from, date!(2026 - 10 - 01));
        assert_eq!(to, date!(2027 - 02 - 01));
    }

    #[test]
    fn gantt_draws_dev_then_qa_and_the_today_line() {
        let rows = vec![row(
            Some(date!(2026 - 12 - 01)),
            Some(date!(2027 - 01 - 16)),
            Some(date!(2027 - 01 - 20)),
        )];
        let (from, to) = (date!(2026 - 12 - 01), date!(2027 - 02 - 01));
        let chart = gantt(&rows, from, to, date!(2026 - 12 - 19));
        let bar = &chart.bars[0];
        let dev = bar.dev.as_ref().unwrap();
        let qa = bar.qa.as_ref().unwrap();
        assert_eq!(qa.x, round1(dev.x + dev.w));
        assert_eq!(
            chart.today_x,
            Some(gantt_x(date!(2026 - 12 - 19), from, to))
        );
        assert_eq!(chart.months.len(), 2);
        assert_eq!(chart.months[0].text, "Dic 2026");
        assert_eq!(chart.months[1].text, "Ene 2027");
        assert!(
            gantt(&rows, from, to, date!(2025 - 01 - 01))
                .today_x
                .is_none()
        );
    }

    #[test]
    fn gantt_row_without_dates_has_no_bars() {
        let chart = gantt(
            &[row(None, None, None)],
            date!(2026 - 12 - 01),
            date!(2027 - 01 - 01),
            date!(2026 - 12 - 19),
        );
        assert!(chart.bars[0].dev.is_none());
        assert!(chart.bars[0].qa.is_none());
        assert!(chart.bars[0].marker.is_none());
    }

    #[test]
    fn gantt_qa_only_rows_start_the_qa_bar_at_the_start_date() {
        let (from, to) = (date!(2027 - 03 - 01), date!(2027 - 05 - 01));
        let chart = gantt(
            &[row(
                Some(date!(2027 - 03 - 01)),
                None,
                Some(date!(2027 - 04 - 29)),
            )],
            from,
            to,
            date!(2027 - 03 - 15),
        );
        assert!(chart.bars[0].dev.is_none());
        assert_eq!(chart.bars[0].qa.as_ref().unwrap().x, GANTT_LABEL_W);
    }

    #[test]
    fn long_labels_are_cut_with_an_ellipsis() {
        let long = "x".repeat(60);
        assert_eq!(truncate(&long, 10).chars().count(), 10);
        assert!(truncate(&long, 10).ends_with('…'));
        assert_eq!(truncate("corto", 10), "corto");
    }
}
