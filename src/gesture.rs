pub const TAP_MAX_MS:    f64 = 180.0;
pub const DRAG_DELAY_MS: f64 = 300.0;
pub const DBL_TAP_MS:    f64 = 300.0;
pub const MOVE_JITTER:   f64 = 3.0;
pub const SWIPE_THR:     f64 = 40.0;
pub const ABS_JITTER:    i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle, Touch, Move, Drag, Done, Two, Three, Four,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Idle  => "IDLE",
            State::Touch => "TOUCH",
            State::Move  => "MOVE",
            State::Drag  => "DRAG",
            State::Done  => "DONE",
            State::Two   => "TWO",
            State::Three => "THREE",
            State::Four  => "FOUR",
        }
    }
}

impl std::fmt::Display for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.label())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Gesture {
    LeftClick,
    RightClick,
    DragStart,
    DragEnd,
    PageForward,
    PageBack,
    MissionCtrl,
    AppExpose,
    NextApp,
    PrevApp,
    LookUp,
    Move(i32, i32),
    Drag(i32, i32),
    ThreeDrag(i32, i32),
    Scroll(i32),
}

impl Gesture {
    pub fn label(&self) -> &'static str {
        match self {
            Self::LeftClick    => "Left Click",
            Self::RightClick   => "Right Click",
            Self::DragStart    => "Drag Start",
            Self::DragEnd      => "Drag End",
            Self::PageForward  => "Page Forward →",
            Self::PageBack     => "← Page Back",
            Self::MissionCtrl  => "Mission Control",
            Self::AppExpose    => "App Exposé",
            Self::NextApp      => "Next App ▶",
            Self::PrevApp      => "◀ Prev App",
            Self::LookUp       => "Look Up",
            Self::Move(..)     => "Move",
            Self::Drag(..)     => "Drag",
            Self::ThreeDrag(..)=> "3-finger Drag",
            Self::Scroll(..)   => "Scroll",
        }
    }

    // Matches the string format the Python GUI expects (same as old Python GestureEngine)
    pub fn to_event_str(&self) -> String {
        match self {
            Self::LeftClick         => "LEFT_CLICK".into(),
            Self::RightClick        => "RIGHT_CLICK".into(),
            Self::DragStart         => "DRAG_START".into(),
            Self::DragEnd           => "DRAG_END".into(),
            Self::PageForward       => "PAGE_FORWARD".into(),
            Self::PageBack          => "PAGE_BACK".into(),
            Self::MissionCtrl       => "MISSION_CTRL".into(),
            Self::AppExpose         => "APP_EXPOSE".into(),
            Self::NextApp           => "NEXT_APP".into(),
            Self::PrevApp           => "PREV_APP".into(),
            Self::LookUp            => "LOOK_UP".into(),
            Self::Move(dx, dy)      => format!("MOVE {:+},{:+}", dx, dy),
            Self::Drag(dx, dy)      => format!("DRAG {:+},{:+}", dx, dy),
            Self::ThreeDrag(dx, dy) => format!("THREE_DRAG {:+},{:+}", dx, dy),
            Self::Scroll(d)         => format!("SCROLL {:+}", d),
        }
    }
}

pub struct GestureEngine {
    pub state:    State,
    pub btn_held: bool,
    t_down:   f64,
    t_tap:    f64,
    cum_x:    f64,
    cum_y:    f64,
    prev_ax:  Option<i32>,
    prev_ay:  Option<i32>,
    locked:   bool,
}

impl GestureEngine {
    pub fn new() -> Self {
        Self {
            state: State::Idle,
            btn_held: false,
            t_down: 0.0,
            t_tap:  0.0,
            cum_x:  0.0,
            cum_y:  0.0,
            prev_ax: None,
            prev_ay: None,
            locked: false,
        }
    }

    pub fn feed(&mut self, fingers: u8, abs_x: u16, abs_y: u16,
                strength: u16, tap: bool, t: f64) -> Vec<Gesture> {
        let valid = strength > 0 && abs_x > 0 && abs_x < 0xFFFF;
        let n = if valid { fingers } else { 0 };

        let (dx, dy) = if valid {
            let ax = abs_x as i32;
            let ay = abs_y as i32;
            let d = if let (Some(px), Some(py)) = (self.prev_ax, self.prev_ay) {
                let rdx = ax - px;
                let rdy = ay - py;
                if rdx.abs() < 150 && rdy.abs() < 150 { (rdx, rdy) } else { (0, 0) }
            } else {
                (0, 0)
            };
            self.prev_ax = Some(ax);
            self.prev_ay = Some(ay);
            d
        } else {
            self.prev_ax = None;
            self.prev_ay = None;
            (0, 0)
        };

        self.cum_x += dx as f64;
        self.cum_y += dy as f64;

        self.step(n, dx, dy, tap, t)
    }

    fn step(&mut self, n: u8, dx: i32, dy: i32, tap: bool, t: f64) -> Vec<Gesture> {
        let s = self.state;
        let mut ev = Vec::new();

        match s {
            State::Idle => {
                match n {
                    1 => self.enter(State::Touch, t),
                    2 => self.enter(State::Two,   t),
                    3 => self.enter(State::Three, t),
                    x if x >= 4 => self.enter(State::Four, t),
                    _ => {}
                }
            }

            State::Touch => {
                let held = (t - self.t_down) * 1000.0;
                let cum  = self.cum_x.abs().max(self.cum_y.abs());
                match n {
                    0 => {
                        if held < TAP_MAX_MS && cum < MOVE_JITTER {
                            ev.push(Gesture::LeftClick);
                            self.t_tap = t;
                            self.enter(State::Done, t);
                        } else {
                            self.enter(State::Idle, t);
                        }
                    }
                    x if x >= 2 => {
                        ev.extend(self.to_multi(n, t));
                    }
                    _ => {
                        if held > DRAG_DELAY_MS && cum < MOVE_JITTER * 3.0 {
                            ev.push(Gesture::DragStart);
                            self.btn_held = true;
                            self.enter(State::Drag, t);
                        } else if cum > MOVE_JITTER {
                            self.enter(State::Move, t);
                        }
                    }
                }
            }

            State::Move => {
                match n {
                    0 => self.enter(State::Idle, t),
                    x if x >= 2 => ev.extend(self.to_multi(n, t)),
                    _ => {
                        if dx.abs() > ABS_JITTER || dy.abs() > ABS_JITTER {
                            ev.push(Gesture::Move(dx, dy));
                        }
                    }
                }
            }

            State::Drag => {
                match n {
                    0 => {
                        ev.push(Gesture::DragEnd);
                        self.btn_held = false;
                        self.enter(State::Idle, t);
                    }
                    x if x >= 2 => {
                        ev.push(Gesture::DragEnd);
                        self.btn_held = false;
                        ev.extend(self.to_multi(n, t));
                    }
                    _ => {
                        if dx.abs() > ABS_JITTER || dy.abs() > ABS_JITTER {
                            ev.push(Gesture::Drag(dx, dy));
                        }
                    }
                }
            }

            State::Done => {
                let gap = (t - self.t_tap) * 1000.0;
                if n > 0 {
                    if gap < DBL_TAP_MS {
                        ev.push(Gesture::DragStart);
                        self.btn_held = true;
                        self.enter(State::Drag, t);
                    } else {
                        self.enter(State::Touch, t);
                    }
                } else if gap > DBL_TAP_MS {
                    self.enter(State::Idle, t);
                }
            }

            State::Two => {
                match n {
                    0 => {
                        let held = (t - self.t_down) * 1000.0;
                        let cum  = self.cum_x.abs().max(self.cum_y.abs());
                        if held < TAP_MAX_MS && cum < MOVE_JITTER {
                            ev.push(Gesture::RightClick);
                        }
                        self.enter(State::Idle, t);
                    }
                    1 => {}  // dropout — stay in Two
                    x if x >= 3 => ev.extend(self.to_multi(n, t)),
                    _ => {
                        if !self.locked {
                            if self.cum_x.abs() > SWIPE_THR {
                                ev.push(if self.cum_x > 0.0 { Gesture::PageForward }
                                        else { Gesture::PageBack });
                                self.locked = true;
                            } else if dy.abs() > ABS_JITTER {
                                ev.push(Gesture::Scroll(-dy));
                            }
                        }
                    }
                }
            }

            State::Three => {
                match n {
                    0 => {
                        if self.btn_held {
                            ev.push(Gesture::DragEnd);
                            self.btn_held = false;
                        }
                        self.enter(State::Idle, t);
                    }
                    1 => self.enter(State::Touch, t),
                    2 => ev.extend(self.to_multi(2, t)),
                    _ => {
                        if !self.locked {
                            let cum = self.cum_x.abs().max(self.cum_y.abs());
                            if tap && cum < MOVE_JITTER {
                                ev.push(Gesture::LookUp);
                            } else {
                                if !self.btn_held {
                                    ev.push(Gesture::DragStart);
                                    self.btn_held = true;
                                }
                                if dx.abs() > ABS_JITTER || dy.abs() > ABS_JITTER {
                                    ev.push(Gesture::ThreeDrag(dx, dy));
                                }
                            }
                        }
                    }
                }
            }

            State::Four => {
                match n {
                    0 => {
                        self.locked = false;
                        self.enter(State::Idle, t);
                    }
                    1 => self.enter(State::Touch, t),
                    2 => ev.extend(self.to_multi(2, t)),
                    3 => ev.extend(self.to_multi(3, t)),
                    _ => {
                        if !self.locked {
                            if self.cum_y.abs() > SWIPE_THR {
                                ev.push(if self.cum_y < 0.0 { Gesture::MissionCtrl }
                                        else { Gesture::AppExpose });
                                self.locked = true;
                            } else if self.cum_x.abs() > SWIPE_THR {
                                ev.push(if self.cum_x > 0.0 { Gesture::NextApp }
                                        else { Gesture::PrevApp });
                                self.locked = true;
                            }
                        }
                    }
                }
            }
        }

        ev
    }

    fn enter(&mut self, new_state: State, t: f64) {
        self.state  = new_state;
        self.t_down = t;
        self.cum_x  = 0.0;
        self.cum_y  = 0.0;
        self.locked = false;
        match new_state {
            State::Idle | State::Touch | State::Two | State::Three | State::Four => {
                self.prev_ax = None;
                self.prev_ay = None;
            }
            _ => {}
        }
    }

    fn to_multi(&mut self, n: u8, t: f64) -> Vec<Gesture> {
        match n {
            2 => self.enter(State::Two,   t),
            3 => self.enter(State::Three, t),
            _ => self.enter(State::Four,  t),
        }
        vec![]
    }
}
