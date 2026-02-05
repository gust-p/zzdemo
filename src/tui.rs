use std::io::{self, Stdout};

use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};
use tui_logger::{TuiLoggerWidget, TuiWidgetState};

use crate::robot::{Lane, Robot};

pub struct App {
    pub robot: Robot,
    pub lane: Lane,
    pub zones: Vec<ZoneInfo>,
    pub should_quit: bool,
    pub log_state: TuiWidgetState,
}

pub struct ZoneInfo {
    pub name: String,
    pub centroid_x: f32,
    pub half_width: f32,
    pub inside: bool,
}

impl App {
    pub fn new(robot: Robot, lane: Lane, zones: Vec<ZoneInfo>) -> Self {
        Self {
            robot,
            lane,
            zones,
            should_quit: false,
            log_state: TuiWidgetState::new(),
        }
    }
}

pub type Tui = Terminal<CrosstermBackend<Stdout>>;

pub fn init_terminal() -> io::Result<Tui> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    Terminal::new(backend)
}

pub fn restore_terminal(terminal: &mut Tui) -> io::Result<()> {
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    Ok(())
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),  // Title
            Constraint::Min(7),     // Lane visualization
            Constraint::Length(10), // Status panel
        ])
        .split(frame.area());

    // Title
    let title = Paragraph::new("Zebra Zone Demo")
        .style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD))
        .alignment(Alignment::Center)
        .block(Block::default().borders(Borders::ALL));
    frame.render_widget(title, chunks[0]);

    // Lane visualization
    draw_lane(frame, chunks[1], app);

    // Status panel
    draw_status(frame, chunks[2], app);
}

fn draw_lane(frame: &mut Frame, area: Rect, app: &App) {
    let block = Block::default().borders(Borders::ALL).title("Lane");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 10 || inner.height < 3 {
        return;
    }

    // Calculate scale: map lane coordinates to terminal columns
    let scale_x = (inner.width as f32 - 2.0) / app.lane.width;

    // Build the lane visualization
    let lane_y = inner.height / 2;

    // Draw lane borders (top and bottom)
    let border_line = "═".repeat(inner.width as usize - 2);
    let top_border = Paragraph::new(format!("╔{}╗", border_line));
    let bot_border = Paragraph::new(format!("╚{}╝", border_line));

    frame.render_widget(
        top_border,
        Rect::new(inner.x, inner.y + lane_y - 1, inner.width, 1),
    );
    frame.render_widget(
        bot_border,
        Rect::new(inner.x, inner.y + lane_y + 1, inner.width, 1),
    );

    // Build middle lane content with zones and robot
    let mut lane_content: Vec<Span> = vec![Span::raw("║")];

    for col in 1..(inner.width - 1) {
        let world_x = (col as f32 - 1.0) / scale_x;
        let robot_col = ((app.robot.x * scale_x) as u16).saturating_add(1);

        // Check if this column is the robot position
        if col == robot_col {
            lane_content.push(Span::styled("ᗧ", Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)));
            continue;
        }

        // Check if this column is inside any zone
        let in_zone = app.zones.iter().any(|z| {
            let z_min = z.centroid_x - z.half_width;
            let z_max = z.centroid_x + z.half_width;
            world_x >= z_min && world_x <= z_max
        });

        if in_zone {
            lane_content.push(Span::styled("▓", Style::default().fg(Color::White)));
        } else {
            lane_content.push(Span::raw(" "));
        }
    }

    lane_content.push(Span::raw("║"));

    let lane_line = Paragraph::new(Line::from(lane_content));
    frame.render_widget(
        lane_line,
        Rect::new(inner.x, inner.y + lane_y, inner.width, 1),
    );
}

fn draw_status(frame: &mut Frame, area: Rect, app: &mut App) {
    let block = Block::default().borders(Borders::ALL).title("Status");
    let inner = block.inner(area);
    frame.render_widget(block, area);

    // Split into left (status), center (publications), right (keymaps)
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(35),
            Constraint::Percentage(40),
            Constraint::Percentage(25),
        ])
        .split(inner);

    // Left column: Status info
    let mut status_lines = vec![];

    // Robot position
    status_lines.push(Line::from(vec![
        Span::raw("Robot: "),
        Span::styled(
            format!("({:.1}, {:.1})", app.robot.x, app.robot.y),
            Style::default().fg(Color::Yellow),
        ),
        if app.robot.paused {
            Span::styled(" [PAUSED]", Style::default().fg(Color::Red))
        } else {
            Span::raw("")
        },
    ]));

    status_lines.push(Line::raw(""));

    // Zone statuses
    status_lines.push(Line::from(Span::raw("Zones:")));
    for zone in &app.zones {
        let status_style = if zone.inside {
            Style::default().fg(Color::Green).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        let status_text = if zone.inside { "INSIDE" } else { "OUTSIDE" };
        status_lines.push(Line::from(vec![
            Span::raw(format!("  {}: ", zone.name)),
            Span::styled(status_text, status_style),
        ]));
    }

    let status = Paragraph::new(status_lines);
    frame.render_widget(status, columns[0]);

    // Center column: Supervisor logs via tui-logger
    let logs_widget = TuiLoggerWidget::default()
        .block(Block::default().borders(Borders::ALL).title("Supervisor Logs"))
        .style_error(Style::default().fg(Color::Red))
        .style_warn(Style::default().fg(Color::Yellow))
        .style_info(Style::default().fg(Color::Green))
        .style_debug(Style::default().fg(Color::Cyan))
        .style_trace(Style::default().fg(Color::Gray))
        .state(&app.log_state);
    frame.render_widget(logs_widget, columns[1]);

    // Right column: Keymaps
    let keymap_lines = vec![
        Line::from(Span::styled(
            "Keymaps",
            Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        )),
        Line::raw(""),
        Line::from(vec![
            Span::styled("←/→", Style::default().fg(Color::Green)),
            Span::raw("   Move"),
        ]),
        Line::from(vec![
            Span::styled("Space", Style::default().fg(Color::Green)),
            Span::raw(" Pause"),
        ]),
        Line::from(vec![
            Span::styled("r", Style::default().fg(Color::Green)),
            Span::raw("     Reset"),
        ]),
        Line::from(vec![
            Span::styled("q", Style::default().fg(Color::Green)),
            Span::raw("     Quit"),
        ]),
    ];

    let keymaps = Paragraph::new(keymap_lines);
    frame.render_widget(keymaps, columns[2]);
}

pub enum InputEvent {
    MoveLeft,
    MoveRight,
    TogglePause,
    Reset,
    Quit,
    None,
}

pub fn handle_input(timeout_ms: u64) -> io::Result<InputEvent> {
    if event::poll(std::time::Duration::from_millis(timeout_ms))?
        && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press {
                return Ok(match key.code {
                    KeyCode::Left => InputEvent::MoveLeft,
                    KeyCode::Right => InputEvent::MoveRight,
                    KeyCode::Char(' ') => InputEvent::TogglePause,
                    KeyCode::Char('r') => InputEvent::Reset,
                    KeyCode::Char('q') => InputEvent::Quit,
                    _ => InputEvent::None,
                });
            }
    Ok(InputEvent::None)
}
