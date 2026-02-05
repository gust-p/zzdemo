mod robot;
mod tui;

use std::collections::HashMap;

use kameo::{
    Actor,
    actor::{ActorRef, Spawn},
    prelude::Message,
};
use kameo_actors::message_bus::{MessageBus, Publish, Register};
use tracing_subscriber::prelude::*;

use crate::robot::{Lane, Position, Robot};
use crate::tui::{App, InputEvent, ZoneInfo, draw, handle_input, init_terminal, restore_terminal};

/// Metrics sent from supervisors to update the TUI
#[derive(Clone, Debug)]
pub enum TuiMetric {
    /// Supervisor received a position and checked intersection
    PositionProcessed {
        zone: String,
        x: f32,
        y: f32,
        inside: bool,
    },
    /// Supervisor published to Zenoh (robot was inside zone)
    ZonePublished {
        zone: String,
        x: f32,
        y: f32,
    },
}

/// Query message to get current zone states
pub struct GetZoneStates;

/// Actor that collects metrics from supervisors and provides state to TUI
#[derive(Actor, Default)]
struct TuiMetricsActor {
    zone_states: HashMap<String, bool>,
}

impl Message<TuiMetric> for TuiMetricsActor {
    type Reply = ();

    async fn handle(
        &mut self,
        msg: TuiMetric,
        _ctx: &mut kameo::prelude::Context<Self, Self::Reply>,
    ) -> Self::Reply {
        match msg {
            TuiMetric::PositionProcessed { zone, inside, .. } => {
                self.zone_states.insert(zone, inside);
            }
            TuiMetric::ZonePublished { .. } => {
                // Logged via tracing, no additional state needed
            }
        }
    }
}

impl Message<GetZoneStates> for TuiMetricsActor {
    type Reply = HashMap<String, bool>;

    async fn handle(
        &mut self,
        _msg: GetZoneStates,
        _ctx: &mut kameo::prelude::Context<Self, Self::Reply>,
    ) -> Self::Reply {
        self.zone_states.clone()
    }
}

struct PositionSubscriber;

impl PositionSubscriber {
    async fn start(bus: ActorRef<MessageBus>) {
        let session = zenoh::open(zenoh::Config::default()).await.unwrap();
        let subscriber = session.declare_subscriber("position").await.unwrap();

        tracing::debug!(target: "subscriber", "PositionSubscriber started, listening on 'position'");

        // Move session into the task to keep it alive
        tokio::spawn(async move {
            let _session = session; // Keep session alive for the lifetime of this task
            tracing::debug!(target: "subscriber", "Subscriber task spawned, waiting for samples...");
            while let Ok(sample) = subscriber.recv_async().await {
                tracing::debug!(target: "subscriber", key = %sample.key_expr(), "Received sample from Zenoh");
                let payload = sample.payload().to_bytes();
                if let Ok(position) = serde_json::from_slice::<Position>(&payload) {
                    tracing::info!(
                        target: "subscriber",
                        x = %position.x,
                        y = %position.y,
                        "Position received, publishing to MessageBus"
                    );
                    let _ = bus.tell(Publish(position)).send().await;
                } else {
                    tracing::warn!(target: "subscriber", "Failed to parse position from payload");
                }
            }
            tracing::warn!(target: "subscriber", "Subscriber loop ended");
        });
    }
}

#[derive(Actor)]
struct ZebraZoneSupervisor {
    area_name: String,
    area: Zone,
    session: zenoh::Session,
    metrics: ActorRef<TuiMetricsActor>,
}

struct Zone {
    centroid: Point,
    half_base_side_size: f32,
    half_height_side_size: f32,
}

type Point = (f32, f32);

impl Zone {
    // Checks if point (x, y) lies within the rectangular zone.
    //
    //     x_min                 x_max
    //        |                   |
    //        v                   v
    //        +-------------------+  <- y_max
    //        |                   |
    //        |         C         |  <- centroid (centroid_x, centroid_y)
    //        |                   |
    //        +-------------------+  <- y_min
    //
    //        |<--- half_base --->|
    //
    // A point intersects if:
    //   x_min <= x <= x_max  AND  y_min <= y <= y_max
    //
    // Where:
    //   x_min = centroid_x - half_base_side_size
    //   x_max = centroid_x + half_base_side_size
    //   y_min = centroid_y - half_height_side_size
    //   y_max = centroid_y + half_height_side_size
    fn intersects(&self, x: f32, y: f32) -> bool {
        let (centroid_x, centroid_y) = self.centroid;

        let x_min = centroid_x - self.half_base_side_size;
        let x_max = centroid_x + self.half_base_side_size;
        let y_min = centroid_y - self.half_height_side_size;
        let y_max = centroid_y + self.half_height_side_size;

        x >= x_min && x <= x_max && y >= y_min && y <= y_max
    }

    // Returns the four corner vertices of the rectangular zone.
    //
    //        [3]─────────────────[2]
    //         │                   │
    //         │         C         │
    //         │                   │
    //        [0]─────────────────[1]
    //
    // Index positions:
    //   [0] = bottom-left  (x_min, y_min)
    //   [1] = bottom-right (x_max, y_min)
    //   [2] = top-right    (x_max, y_max)
    //   [3] = top-left     (x_min, y_max)
    #[allow(dead_code)]
    fn vertexes(&self) -> [Point; 4] {
        let (centroid_x, centroid_y) = self.centroid;

        let x_min = centroid_x - self.half_base_side_size;
        let x_max = centroid_x + self.half_base_side_size;
        let y_min = centroid_y - self.half_height_side_size;
        let y_max = centroid_y + self.half_height_side_size;

        [
            (x_min, y_min),
            (x_max, y_min),
            (x_max, y_max),
            (x_min, y_max),
        ]
    }
}

impl ZebraZoneSupervisor {
    fn check_interception(&self, x: f32, y: f32) -> bool {
        self.area.intersects(x, y)
    }

    async fn send(&self, msg: Position) {
        let _ = self
            .session
            .put(
                &self.area_name,
                serde_json::to_string(&msg).unwrap().into_bytes(),
            )
            .await;
    }
}

impl Message<Position> for ZebraZoneSupervisor {
    type Reply = ();

    async fn handle(
        &mut self,
        msg: Position,
        _ctx: &mut kameo::prelude::Context<Self, Self::Reply>,
    ) -> Self::Reply {
        let inside = self.check_interception(msg.x, msg.y);

        // Send metric about position being processed
        let _ = self
            .metrics
            .tell(TuiMetric::PositionProcessed {
                zone: self.area_name.clone(),
                x: msg.x,
                y: msg.y,
                inside,
            })
            .send()
            .await;

        if inside {
            // Log the publication using tracing
            tracing::info!(
                target: "supervisor",
                zone = %self.area_name,
                x = %msg.x,
                y = %msg.y,
                "Published to Zenoh"
            );
            self.send(msg).await;

            // Send metric about zone publication
            let _ = self
                .metrics
                .tell(TuiMetric::ZonePublished {
                    zone: self.area_name.clone(),
                    x: msg.x,
                    y: msg.y,
                })
                .send()
                .await;
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize tui-logger - block all by default, enable our targets
    tui_logger::init_logger(log::LevelFilter::Trace).unwrap();
    tui_logger::set_default_level(log::LevelFilter::Off);
    tui_logger::set_level_for_target("supervisor", log::LevelFilter::Trace);
    tui_logger::set_level_for_target("subscriber", log::LevelFilter::Trace);

    // Setup tracing with tui-logger layer
    let tui_logger_layer = tui_logger::tracing_subscriber_layer();
    tracing_subscriber::registry().with(tui_logger_layer).init();

    // Test log to verify tui-logger is working
    tracing::info!(target: "supervisor", "TUI Logger initialized");

    // Open Zenoh session for publishing robot position
    let session = zenoh::open(zenoh::Config::default()).await.unwrap();

    // Create message bus
    let message_bus = MessageBus::new(kameo_actors::DeliveryStrategy::Guaranteed);
    let message_bus_ref = MessageBus::spawn(message_bus);

    // Start PositionSubscriber (subscribes to position from Zenoh)
    PositionSubscriber::start(message_bus_ref.clone()).await;

    // Create TUI metrics actor
    let metrics_actor = TuiMetricsActor::spawn(TuiMetricsActor::default());

    // Define zones
    let zone1 = Zone {
        centroid: (3.0, 1.0),
        half_base_side_size: 1.0,
        half_height_side_size: 1.0,
    };
    let zone2 = Zone {
        centroid: (7.0, 1.0),
        half_base_side_size: 1.0,
        half_height_side_size: 1.0,
    };

    // Create supervisors with Zenoh sessions and metrics actor
    let session1 = zenoh::open(zenoh::Config::default()).await.unwrap();
    let supervisor1 = ZebraZoneSupervisor::spawn(ZebraZoneSupervisor {
        area_name: "zone_1".to_string(),
        area: zone1,
        session: session1,
        metrics: metrics_actor.clone(),
    });

    let session2 = zenoh::open(zenoh::Config::default()).await.unwrap();
    let supervisor2 = ZebraZoneSupervisor::spawn(ZebraZoneSupervisor {
        area_name: "zone_2".to_string(),
        area: zone2,
        session: session2,
        metrics: metrics_actor.clone(),
    });

    // Register supervisors with message bus
    message_bus_ref
        .tell(Register(supervisor1.recipient::<Position>()))
        .send()
        .await?;
    message_bus_ref
        .tell(Register(supervisor2.recipient::<Position>()))
        .send()
        .await?;

    // Initialize TUI
    let lane = Lane::new(10.0, 2.0);
    let robot = Robot::new(0.0, 1.0);
    let zones = vec![
        ZoneInfo {
            name: "zone_1".to_string(),
            centroid_x: 3.0,
            half_width: 1.0,
            inside: false,
        },
        ZoneInfo {
            name: "zone_2".to_string(),
            centroid_x: 7.0,
            half_width: 1.0,
            inside: false,
        },
    ];
    let mut app = App::new(robot, lane, zones);

    let mut terminal = init_terminal()?;

    // Main loop
    loop {
        // Draw
        terminal.draw(|frame| draw(frame, &mut app))?;

        // Handle input (non-blocking, 50ms timeout)
        match handle_input(50)? {
            InputEvent::MoveLeft => app.robot.move_left(),
            InputEvent::MoveRight => app.robot.move_right(&app.lane),
            InputEvent::TogglePause => app.robot.toggle_pause(),
            InputEvent::Reset => app.robot.reset(),
            InputEvent::Quit => {
                app.should_quit = true;
                break;
            }
            InputEvent::None => {
                // Auto-advance robot
                app.robot.tick(&app.lane);
            }
        }

        // Publish robot position to Zenoh position topic
        let position = app.robot.position();
        let payload = serde_json::to_string(&position)?;
        let _ = session.put("position", payload.into_bytes()).await;

        // Query metrics actor for zone states (updated by supervisors via MessageBus)
        if let Ok(zone_states) = metrics_actor.ask(GetZoneStates).send().await {
            for zone in &mut app.zones {
                if let Some(&inside) = zone_states.get(&zone.name) {
                    zone.inside = inside;
                }
            }
        }
    }

    restore_terminal(&mut terminal)?;
    Ok(())
}
