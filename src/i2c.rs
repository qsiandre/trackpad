use rppal::gpio::{Gpio, IoPin, Level, Mode};
use std::time::{Duration, Instant};

pub const SDA: u8 = 3;
pub const SCL: u8 = 2;
pub const ADDR: u8 = 0x74;
const DELAY: Duration = Duration::from_micros(10);
const STRETCH_TO: Duration = Duration::from_millis(100);

pub const READ_REG_HI: u8   = 0x00;
pub const READ_REG_LO: u8   = 0x0F;
pub const READ_COUNT: usize = 13;

const OFF_G0:       usize = 0;
const OFF_FINGERS:  usize = 2;
const OFF_ABS_X:    usize = 7;
const OFF_ABS_Y:    usize = 9;
const OFF_STRENGTH: usize = 11;

const SHOW_RESET: u8 = 0x80;
const SYS_CTRL0_HI: u8 = 0x04; const SYS_CTRL0_LO: u8 = 0x31;
const SYS_CFG0_HI:  u8 = 0x05; const SYS_CFG0_LO:  u8 = 0x8E;
const SYS_CFG1_HI:  u8 = 0x05; const SYS_CFG1_LO:  u8 = 0x8F;
const ACK_RESET: u8    = 0x80;
const SETUP_CFG0: u8   = 0x4C;

pub struct Bus {
    sda: IoPin,
    scl: IoPin,
}

impl Bus {
    pub fn new() -> rppal::gpio::Result<Self> {
        let gpio = Gpio::new()?;
        let sda = gpio.get(SDA)?.into_io(Mode::Input);
        let scl = gpio.get(SCL)?.into_io(Mode::Input);
        Ok(Self { sda, scl })
    }

    fn d() { std::thread::sleep(DELAY); }

    fn sda_hi(&mut self) {
        self.sda.set_mode(Mode::Input);

    }
    fn sda_lo(&mut self) {
        self.sda.set_mode(Mode::Output);
        self.sda.write(Level::Low);
    }
    fn scl_hi(&mut self) {
        self.scl.set_mode(Mode::Input);

    }
    fn scl_lo(&mut self) {
        self.scl.set_mode(Mode::Output);
        self.scl.write(Level::Low);
    }
    fn rd_sda(&mut self) -> bool {
        self.sda.set_mode(Mode::Input);

        self.sda.read() == Level::High
    }
    pub fn rd_scl(&mut self) -> bool {
        self.scl.set_mode(Mode::Input);

        self.scl.read() == Level::High
    }

    fn start(&mut self) {
        self.sda_hi(); self.scl_hi(); Self::d();
        self.sda_lo(); Self::d();
        self.scl_lo(); Self::d();
    }
    fn stop(&mut self) {
        self.sda_lo(); Self::d();
        self.scl_hi(); Self::d();
        self.sda_hi(); Self::d();
    }

    fn write_bit(&mut self, bit: bool) {
        if bit { self.sda_hi(); } else { self.sda_lo(); }
        Self::d();
        self.scl_hi(); Self::d();
        let t = Instant::now();
        while !self.rd_scl() {
            if t.elapsed() > STRETCH_TO { break; }
        }
        self.scl_lo(); Self::d();
    }
    fn read_bit(&mut self) -> bool {
        self.sda_hi(); Self::d();
        self.scl_hi(); Self::d();
        let t = Instant::now();
        while !self.rd_scl() {
            if t.elapsed() > STRETCH_TO { break; }
        }
        let bit = self.rd_sda();
        self.scl_lo(); Self::d();
        bit
    }
    fn write_byte(&mut self, byte: u8) -> bool {
        for i in (0..8).rev() {
            self.write_bit((byte >> i) & 1 != 0);
        }
        !self.read_bit()  // ACK = low = true
    }
    fn read_byte(&mut self, ack: bool) -> u8 {
        let mut val = 0u8;
        for _ in 0..8 {
            val = (val << 1) | self.read_bit() as u8;
        }
        self.write_bit(!ack);
        val
    }

    fn end_comms(&mut self) {
        self.start();
        let _ = self.write_byte((ADDR << 1) | 0);
        let _ = self.write_byte(0xEE);
        let _ = self.write_byte(0xEE);
        let _ = self.write_byte(0x00);
        self.stop();
    }

    pub fn bus_recovery(&mut self) {
        self.sda_hi();
        for _ in 0..9 {
            self.scl_lo(); Self::d();
            self.scl_hi(); Self::d();
            if self.rd_sda() { break; }
        }
        self.stop();
        std::thread::sleep(Duration::from_millis(10));
    }

    fn try_init(&mut self) -> bool {
        let mut ok = false;
        for _ in 0..10 {
            self.start();
            if self.write_byte((ADDR << 1) | 0) { ok = true; break; }
            self.stop();
            std::thread::sleep(Duration::from_micros(300));
        }
        if !ok { return false; }

        self.write_byte(SYS_CTRL0_HI);
        self.write_byte(SYS_CTRL0_LO);
        self.write_byte(ACK_RESET);
        self.stop();

        self.start(); self.write_byte((ADDR << 1) | 0);
        self.write_byte(SYS_CFG0_HI); self.write_byte(SYS_CFG0_LO);
        self.write_byte(SETUP_CFG0);
        self.stop();

        self.start(); self.write_byte((ADDR << 1) | 0);
        self.write_byte(SYS_CFG1_HI); self.write_byte(SYS_CFG1_LO);
        self.write_byte(0x04);
        self.stop();

        self.end_comms();
        std::thread::sleep(Duration::from_millis(250));
        true
    }

    pub fn init_device(&mut self, attempts: u32, retry_delay: Duration) -> bool {
        for attempt in 1..=attempts {
            if self.try_init() {
                if attempt > 1 {
                    eprintln!("  init succeeded on attempt {attempt}");
                }
                return true;
            }
            eprint!("  init attempt {attempt}/{attempts} failed");
            if attempt < attempts {
                eprintln!(" — retrying in {:.1}s", retry_delay.as_secs_f32());
                self.bus_recovery();
                std::thread::sleep(retry_delay);
            } else {
                eprintln!();
            }
        }
        false
    }

    pub fn read_window(&mut self, timeout: Duration) -> (Option<[u8; READ_COUNT]>, u32) {
        let deadline = Instant::now() + timeout;
        let mut attempts = 0u32;
        while Instant::now() < deadline {
            self.start();
            if !self.write_byte((ADDR << 1) | 0) {
                self.stop(); attempts += 1;
                if attempts > 6 { std::thread::sleep(Duration::from_micros(500)); }
                continue;
            }
            self.write_byte(READ_REG_HI);
            self.write_byte(READ_REG_LO);
            self.start();
            if !self.write_byte((ADDR << 1) | 1) {
                self.stop(); attempts += 1;
                if attempts > 6 { std::thread::sleep(Duration::from_micros(500)); }
                continue;
            }
            let mut data = [0u8; READ_COUNT];
            for i in 0..READ_COUNT {
                data[i] = self.read_byte(i < READ_COUNT - 1);
            }
            self.stop();
            self.end_comms();
            std::thread::sleep(Duration::from_micros(60));
            return (Some(data), attempts);
        }
        (None, attempts)
    }

    pub fn parse(data: &[u8; READ_COUNT]) -> Frame {
        let g0       = data[OFF_G0];
        let fingers  = data[OFF_FINGERS];
        let abs_x    = u16::from_be_bytes([data[OFF_ABS_X],    data[OFF_ABS_X + 1]]);
        let abs_y    = u16::from_be_bytes([data[OFF_ABS_Y],    data[OFF_ABS_Y + 1]]);
        let strength = u16::from_be_bytes([data[OFF_STRENGTH], data[OFF_STRENGTH + 1]]);
        Frame {
            fingers,
            abs_x,
            abs_y,
            strength,
            tap:      g0 & 0x01 != 0,
            show_rst: g0 & SHOW_RESET != 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Frame {
    pub fingers:  u8,
    pub abs_x:    u16,
    pub abs_y:    u16,
    pub strength: u16,
    pub tap:      bool,
    pub show_rst: bool,
}
