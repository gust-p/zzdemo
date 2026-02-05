use serde::{Deserialize, Serialize};

#[derive(Clone, Copy)]
pub struct Lane {
    pub width: f32,
    #[allow(dead_code)]
    pub height: f32,
}

impl Lane {
    pub fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

pub struct Robot {
    pub x: f32,
    pub y: f32,
    pub paused: bool,
}

impl Robot {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y, paused: false }
    }

    pub fn tick(&mut self, lane: &Lane) {
        if self.paused {
            return;
        }
        self.x += 0.1;
        if self.x > lane.width {
            self.x = 0.0;
        }
    }

    pub fn move_left(&mut self) {
        self.x -= 0.5;
        if self.x < 0.0 {
            self.x = 0.0;
        }
    }

    pub fn move_right(&mut self, lane: &Lane) {
        self.x += 0.5;
        if self.x > lane.width {
            self.x = lane.width;
        }
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    pub fn reset(&mut self) {
        self.x = 0.0;
        self.paused = false;
    }

    pub fn position(&self) -> Position {
        Position { x: self.x, y: self.y }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct Position {
    pub x: f32,
    pub y: f32,
}
