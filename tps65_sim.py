#!/usr/bin/env python3
"""TPS65 trackpad — GUI renderer.
I2C reading and gesture engine run in a Rust worker subprocess.
"""

import sys
import os
import time
import collections
import queue
import threading
import json
import subprocess
import tkinter as tk

ABS_JITTER = 3

# ── Shared state ──────────────────────────────────────────────────────────────
_gui_q = queue.SimpleQueue()
_proc  = None

# ── Rust worker process ───────────────────────────────────────────────────────

def _find_worker():
    here = os.path.dirname(os.path.abspath(__file__))
    for rel in ('target/release/tps65_worker',
                'target/debug/tps65_worker'):
        p = os.path.join(here, rel)
        if os.path.isfile(p):
            return p
    return None

def _reader_thread(proc):
    for line in proc.stdout:
        try:
            _gui_q.put(json.loads(line))
        except Exception:
            pass

# ── Gesture engine ────────────────────────────────────────────────────────────

TAP_MAX_MS    = 180
DRAG_DELAY_MS = 300
DBL_TAP_MS    = 300
DBL_TAP2_MS   = 300
MOVE_JITTER   = 3
SWIPE_THR     = 40

GS_IDLE  = 'IDLE'
GS_TOUCH = 'TOUCH'
GS_MOVE  = 'MOVE'
GS_DRAG  = 'DRAG'
GS_DONE  = 'DONE'
GS_TWO   = 'TWO'
GS_THREE = 'THREE'
GS_FOUR  = 'FOUR'

# (label, color)
GESTURE_META = {
    'LEFT_CLICK'    : ('Left Click',       '#44cc88'),
    'RIGHT_CLICK'   : ('Right Click',      '#cc8844'),
    'DRAG_START'    : ('Drag Start',       '#ff8833'),
    'DRAG_END'      : ('Drag End',         '#cc6622'),
    'SMART_ZOOM_IN' : ('Smart Zoom In',    '#88ccff'),
    'SMART_ZOOM_OUT': ('Smart Zoom Out',   '#4499cc'),
    'PAGE_FORWARD'  : ('Page Forward  →',  '#ccaa33'),
    'PAGE_BACK'     : ('←  Page Back',     '#ccaa33'),
    'MISSION_CTRL'  : ('Mission Control',  '#aa44cc'),
    'APP_EXPOSE'    : ('App Exposé',       '#8833cc'),
    'NEXT_APP'      : ('Next App  ▶',      '#cc44aa'),
    'PREV_APP'      : ('◀  Prev App',      '#cc44aa'),
    'SHOW_DESKTOP'  : ('Show Desktop',     '#4488cc'),
    'LOOK_UP'       : ('Look Up',          '#668899'),
    'SCROLL'        : ('Scroll',           '#33aacc'),
    'MOVE'          : ('Move',             '#3366aa'),
    'DRAG'          : ('Drag',             '#ff8833'),
    'THREE_DRAG'    : ('3-finger Drag',    '#ff6622'),
}


class GestureEngine:
    def __init__(self):
        self._state    = GS_IDLE
        self._t_down   = 0.0
        self._t_tap    = 0.0
        self._t_2tap   = 0.0
        self._cum_x    = 0.0
        self._cum_y    = 0.0
        self._prev_ax  = None
        self._prev_ay  = None
        self._btn_held = False
        self._locked   = False
        self._zoom_on  = False

    @property
    def state(self):
        return self._state

    @property
    def btn_held(self):
        return self._btn_held

    def feed(self, fingers, abs_x, abs_y, strength, tap, t):
        """Feed one frame; return list of gesture-name strings."""
        valid = strength > 0 and 0 < abs_x < 0xFFFF
        n     = fingers if valid else 0

        dx = dy = 0
        if valid and self._prev_ax is not None:
            rdx = abs_x - self._prev_ax
            rdy = abs_y - self._prev_ay
            if abs(rdx) < 150 and abs(rdy) < 150:
                dx, dy = rdx, rdy
        if valid:
            self._prev_ax, self._prev_ay = abs_x, abs_y
        else:
            self._prev_ax = self._prev_ay = None

        self._cum_x += dx
        self._cum_y += dy

        return self._step(n, dx, dy, tap, t)

    def _step(self, n, dx, dy, tap, t):
        s      = self._state
        events = []

        if s == GS_IDLE:
            if   n == 1: self._enter(GS_TOUCH, t)
            elif n == 2: self._enter(GS_TWO,   t)
            elif n == 3: self._enter(GS_THREE, t)
            elif n >= 4: self._enter(GS_FOUR,  t)

        elif s == GS_TOUCH:
            held = (t - self._t_down) * 1000
            cum  = max(abs(self._cum_x), abs(self._cum_y))
            if n == 0:
                if held < TAP_MAX_MS and cum < MOVE_JITTER:
                    events.append('LEFT_CLICK')
                    self._t_tap = t
                    self._enter(GS_DONE, t)
                else:
                    self._enter(GS_IDLE, t)
            elif n >= 2:
                events += self._to_multi(n, t)
            elif held > DRAG_DELAY_MS and cum < MOVE_JITTER * 3:
                events.append('DRAG_START')
                self._btn_held = True
                self._enter(GS_DRAG, t)
            elif cum > MOVE_JITTER:
                self._enter(GS_MOVE, t)

        elif s == GS_MOVE:
            if n == 0:
                self._enter(GS_IDLE, t)
            elif n >= 2:
                events += self._to_multi(n, t)
            elif abs(dx) > ABS_JITTER or abs(dy) > ABS_JITTER:
                events.append(f'MOVE {dx:+d},{dy:+d}')

        elif s == GS_DRAG:
            if n == 0:
                events.append('DRAG_END')
                self._btn_held = False
                self._enter(GS_IDLE, t)
            elif n >= 2:
                events.append('DRAG_END')
                self._btn_held = False
                events += self._to_multi(n, t)
            elif abs(dx) > ABS_JITTER or abs(dy) > ABS_JITTER:
                events.append(f'DRAG {dx:+d},{dy:+d}')

        elif s == GS_DONE:
            gap = (t - self._t_tap) * 1000
            if n > 0:
                if gap < DBL_TAP_MS:
                    events.append('DRAG_START')
                    self._btn_held = True
                    self._enter(GS_DRAG, t)
                else:
                    self._enter(GS_TOUCH, t)
            elif gap > DBL_TAP_MS:
                self._enter(GS_IDLE, t)

        elif s == GS_TWO:
            if n == 0:
                # Detect right-click on lift: chip never fires tap bit for
                # 2-finger taps, so check duration + movement at lift time.
                held = (t - self._t_down) * 1000
                cum  = max(abs(self._cum_x), abs(self._cum_y))
                if held < TAP_MAX_MS and cum < MOVE_JITTER:
                    events.append('RIGHT_CLICK')
                self._enter(GS_IDLE, t)
            elif n == 1:
                # Single-finger dropout mid-gesture (chip briefly drops one
                # contact) — stay in TWO rather than jumping to TOUCH, which
                # would cause a spurious LEFT_CLICK on the next lift.
                pass
            elif n >= 3:
                events += self._to_multi(n, t)
            elif not self._locked:
                if abs(self._cum_x) > SWIPE_THR:
                    events.append('PAGE_FORWARD' if self._cum_x > 0 else 'PAGE_BACK')
                    self._locked = True
                elif abs(dy) > ABS_JITTER:
                    events.append(f'SCROLL {-dy:+d}')

        elif s == GS_THREE:
            if n == 0:
                if self._btn_held:
                    events.append('DRAG_END')
                    self._btn_held = False
                self._enter(GS_IDLE, t)
            elif n == 1:
                self._enter(GS_TOUCH, t)
            elif n == 2:
                events += self._to_multi(2, t)
            elif not self._locked:
                if tap and max(abs(self._cum_x), abs(self._cum_y)) < MOVE_JITTER:
                    events.append('LOOK_UP')
                else:
                    if not self._btn_held:
                        events.append('DRAG_START')
                        self._btn_held = True
                    if abs(dx) > ABS_JITTER or abs(dy) > ABS_JITTER:
                        events.append(f'THREE_DRAG {dx:+d},{dy:+d}')

        elif s == GS_FOUR:
            if n == 0:
                self._enter(GS_IDLE, t)
                self._locked = False
            elif n == 1:
                self._enter(GS_TOUCH, t)
            elif n == 2:
                events += self._to_multi(2, t)
            elif n == 3:
                events += self._to_multi(3, t)
            elif not self._locked:
                if abs(self._cum_y) > SWIPE_THR:
                    events.append('MISSION_CTRL' if self._cum_y < 0 else 'APP_EXPOSE')
                    self._locked = True
                elif abs(self._cum_x) > SWIPE_THR:
                    events.append('NEXT_APP' if self._cum_x > 0 else 'PREV_APP')
                    self._locked = True

        return events

    def _enter(self, new_state, t):
        self._state  = new_state
        self._t_down = t
        self._cum_x  = self._cum_y = 0.0
        self._locked = False
        if new_state in (GS_IDLE, GS_TOUCH, GS_TWO, GS_THREE, GS_FOUR):
            self._prev_ax = self._prev_ay = None

    def _to_multi(self, n, t):
        if   n == 2: self._enter(GS_TWO,   t)
        elif n == 3: self._enter(GS_THREE, t)
        elif n >= 4: self._enter(GS_FOUR,  t)
        return []

# ── GUI ───────────────────────────────────────────────────────────────────────

CW, CH = 480, 320
TRAIL  = 60
BG     = '#0d0d1a'
CBG    = '#111126'
GRID   = '#1a1a33'
BORDER = '#2a2a55'

STATE_COLORS = {
    GS_IDLE : ('#1a2a1a', '#33aa55'),
    GS_TOUCH: ('#1a1a2a', '#3355aa'),
    GS_MOVE : ('#1a2233', '#4488cc'),
    GS_DRAG : ('#2a1a00', '#cc7722'),
    GS_DONE : ('#002a15', '#33cc77'),
    GS_TWO  : ('#001a2a', '#2266cc'),
    GS_THREE: ('#15002a', '#7733cc'),
    GS_FOUR : ('#2a0018', '#cc3388'),
}


class SimGUI:
    def __init__(self, root):
        self.root    = root
        root.title("TPS65 Sim")
        root.configure(bg=BG)
        root.resizable(False, False)

        self._cx        = float(CW // 2)
        self._cy        = float(CH // 2)
        self._trail     = collections.deque(maxlen=TRAIL)
        self._fingers   = 0
        self._flash     = None
        self._prev_ax   = None
        self._prev_ay   = None
        self._btn_held  = False
        self._cur_state = GS_IDLE

        self._build()
        self._poll()

    # ── layout ────────────────────────────────────────────────────────────────

    def _build(self):
        outer = tk.Frame(self.root, bg=BG)
        outer.pack(fill=tk.BOTH, expand=True)

        # ── left: trackpad canvas ─────────────────────────────────────────────
        left = tk.Frame(outer, bg=BG)
        left.pack(side=tk.LEFT, padx=(10, 5), pady=10)

        self.canvas = tk.Canvas(left, width=CW, height=CH,
                                bg=CBG, highlightthickness=1,
                                highlightbackground=BORDER)
        self.canvas.pack()
        self._draw_grid()

        self._status = tk.StringVar(value='waiting…')
        tk.Label(left, textvariable=self._status, bg=BG, fg='#556688',
                 font=('monospace', 9), anchor='w').pack(fill=tk.X, pady=(3, 0))

        self._hz_var = tk.StringVar(value='')
        tk.Label(left, textvariable=self._hz_var, bg=BG, fg='#445566',
                 font=('monospace', 8), anchor='w').pack(fill=tk.X)

        # ── right: gesture demo panel ─────────────────────────────────────────
        right = tk.Frame(outer, bg=BG, width=260)
        right.pack(side=tk.LEFT, padx=(0, 10), pady=10, fill=tk.Y)
        right.pack_propagate(False)

        tk.Label(right, text='Gesture Engine', bg=BG, fg='#445566',
                 font=('monospace', 9, 'bold')).pack(anchor='w', pady=(0, 6))

        # State machine boxes
        self._state_labels = {}
        state_grid = tk.Frame(right, bg=BG)
        state_grid.pack(fill=tk.X, pady=(0, 8))
        states = [GS_IDLE, GS_TOUCH, GS_MOVE, GS_DRAG,
                  GS_DONE, GS_TWO,   GS_THREE, GS_FOUR]
        for i, s in enumerate(states):
            bg_off, _ = STATE_COLORS[s]
            lbl = tk.Label(state_grid, text=s, bg=bg_off, fg='#445566',
                           font=('monospace', 8, 'bold'),
                           width=7, relief=tk.FLAT, pady=4)
            lbl.grid(row=i // 4, column=i % 4, padx=2, pady=2)
            self._state_labels[s] = lbl

        # Current gesture display
        gf = tk.Frame(right, bg='#0a0a18', highlightthickness=1,
                      highlightbackground=BORDER)
        gf.pack(fill=tk.X, pady=(0, 8), ipady=6)
        self._gesture_var = tk.StringVar(value='—')
        self._gesture_lbl = tk.Label(gf, textvariable=self._gesture_var,
                                     bg='#0a0a18', fg='#334455',
                                     font=('monospace', 15, 'bold'), anchor='center')
        self._gesture_lbl.pack(fill=tk.X, padx=8)

        self._detail_var = tk.StringVar(value='')
        tk.Label(gf, textvariable=self._detail_var,
                 bg='#0a0a18', fg='#334466',
                 font=('monospace', 8), anchor='center').pack(fill=tk.X, padx=8)

        # Gesture log
        tk.Label(right, text='Log', bg=BG, fg='#334455',
                 font=('monospace', 8)).pack(anchor='w')
        self._log = tk.Text(right, bg='#090912', fg='#556688',
                            font=('monospace', 8), state=tk.DISABLED,
                            relief=tk.FLAT, highlightthickness=1,
                            highlightbackground=BORDER, cursor='arrow')
        self._log.pack(fill=tk.BOTH, expand=True)
        for name, (_, color) in GESTURE_META.items():
            self._log.tag_config(name.split()[0], foreground=color)
        self._log.tag_config('state', foreground='#334466')
        self._log.tag_config('error', foreground='#cc3333')

        self._update_state_display(GS_IDLE)

    # ── canvas ────────────────────────────────────────────────────────────────

    def _draw_grid(self):
        for x in range(0, CW, 40):
            self.canvas.create_line(x, 0, x, CH, fill=GRID, tags='grid')
        for y in range(0, CH, 40):
            self.canvas.create_line(0, y, CW, y, fill=GRID, tags='grid')

    def _redraw(self):
        self.canvas.delete('dyn')
        pts = list(self._trail)
        n   = len(pts)
        for i, (x, y) in enumerate(pts):
            t   = i / max(n - 1, 1)
            r   = 1 + t * 3
            lum = int(30 + t * 130)
            col = f'#{lum:02x}{min(255,lum+20):02x}{min(255,lum+80):02x}'
            self.canvas.create_oval(x-r, y-r, x+r, y+r,
                                    fill=col, outline='', tags='dyn')

        x, y = self._cx, self._cy
        if self._flash and time.time() < self._flash[1]:
            self.canvas.create_oval(x-20, y-20, x+20, y+20,
                                    fill='', outline=self._flash[0],
                                    width=2, tags='dyn')

        if self._fingers > 0:
            r   = 7 + self._fingers * 2
            col = '#3366ff' if self._fingers >= 2 else '#55aaff'
            if self._btn_held:
                col = '#ff8833'
            self.canvas.create_oval(x-r, y-r, x+r, y+r,
                                    fill=col, outline='#ffffff', width=1, tags='dyn')
            self.canvas.create_text(x, y, text=str(self._fingers),
                                    fill='white', font=('monospace', 7, 'bold'),
                                    tags='dyn')
        else:
            self.canvas.create_oval(x-4, y-4, x+4, y+4,
                                    fill='#334455', outline='#556677',
                                    width=1, tags='dyn')

    # ── demo panel helpers ────────────────────────────────────────────────────

    def _update_state_display(self, state):
        for s, lbl in self._state_labels.items():
            bg_off, bg_on = STATE_COLORS[s]
            if s == state:
                lbl.config(bg=bg_on, fg='#ffffff')
            else:
                lbl.config(bg=bg_off, fg='#445566')

    def _show_gesture(self, name, detail=''):
        key = name.split()[0]
        label, color = GESTURE_META.get(key, (name, '#778899'))
        self._gesture_var.set(label)
        self._gesture_lbl.config(fg=color)
        self._detail_var.set(detail)
        if 'CLICK' in name or name in ('DRAG_START', 'DRAG_END'):
            self._flash = (color, time.time() + 0.20)

    def _log_append(self, text, tag=''):
        self._log.config(state=tk.NORMAL)
        self._log.insert(tk.END, text + '\n', tag or None)
        self._log.see(tk.END)
        if int(self._log.index('end-1c').split('.')[0]) > 400:
            self._log.delete('1.0', '80.0')
        self._log.config(state=tk.DISABLED)

    # ── queue polling ─────────────────────────────────────────────────────────

    def _poll(self):
        try:
            while True:
                self._handle(_gui_q.get_nowait())
        except queue.Empty:
            pass
        self.root.after(16, self._poll)

    def _handle(self, ev):
        if ev['type'] == 'touch':
            f  = ev['fingers']
            ax = ev['abs_x']
            ay = ev['abs_y']
            st = ev['strength']
            t  = ev['t']

            self._fingers = f
            self._status.set(
                f"fingers:{f}  abs:({ax:4d},{ay:4d})  strength:{st:5d}"
            )
            self._hz_var.set(
                f"{ev['hz']:.0f} Hz   retries:{ev['retries']}"
            )

            # ── trail cursor ──────────────────────────────────────────────────
            if f > 0 and 0 < ax < 0xFFFF and st > 0:
                if self._prev_ax is not None:
                    dx = ax - self._prev_ax
                    dy = ay - self._prev_ay
                    if abs(dx) > 150 or abs(dy) > 150:
                        self._prev_ax, self._prev_ay = ax, ay
                    else:
                        if abs(dx) > ABS_JITTER:
                            self._cx = max(4, min(CW-4, self._cx + dx))
                        if abs(dy) > ABS_JITTER:
                            self._cy = max(4, min(CH-4, self._cy + dy))
                        if abs(dx) > ABS_JITTER or abs(dy) > ABS_JITTER:
                            self._trail.append((self._cx, self._cy))
                        self._prev_ax, self._prev_ay = ax, ay
                else:
                    self._prev_ax, self._prev_ay = ax, ay
            else:
                self._prev_ax = None
                if f == 0:
                    self._trail.clear()

            # ── gestures from Rust worker ─────────────────────────────────────
            self._btn_held = ev.get('btn_held', False)
            gestures   = ev.get('gestures', [])
            new_state  = ev.get('state', GS_IDLE)

            for g in gestures:
                key = g.split()[0]
                meta = GESTURE_META.get(key)
                if meta:
                    label, color = meta
                    if ' ' in g:
                        coords = g[len(key)+1:]
                        self._show_gesture(key, coords)
                        if key not in ('MOVE', 'DRAG', 'THREE_DRAG', 'SCROLL'):
                            self._log_append(f"{label}  {coords}", key)
                    else:
                        self._show_gesture(key)
                        self._log_append(label, key)

            if new_state != self._cur_state:
                self._cur_state = new_state
                self._update_state_display(new_state)
                self._log_append(f'→ {new_state}', 'state')

            self._redraw()

        elif ev['type'] == 'conn':
            sda = 'HI' if ev['sda'] else 'LO'
            scl = 'HI' if ev['scl'] else 'LO'
            self._status.set(f"NACK ×{ev['failures']}  SDA={sda} SCL={scl}")

        elif ev['type'] == 'error':
            self._status.set('ERR ' + ev['msg'])
            self._log_append('ERR ' + ev['msg'], 'error')

# ── Main ──────────────────────────────────────────────────────────────────────

def main():
    global _proc
    worker_bin = _find_worker()
    if not worker_bin:
        print("tps65_worker binary not found — run: cd tps65 && cargo build --release")
        sys.exit(1)

    log_path = f"session_{int(time.time())}.jsonl"
    print(f"Starting worker: {worker_bin}")
    print(f"Recording to {log_path}")

    _proc = subprocess.Popen(
        [worker_bin, log_path],
        stdout=subprocess.PIPE,
        bufsize=1,
        text=True,
    )

    t = threading.Thread(target=_reader_thread, args=(_proc,), daemon=True)
    t.start()

    def on_close():
        _proc.terminate()
        root.destroy()

    root = tk.Tk()
    SimGUI(root)
    root.protocol("WM_DELETE_WINDOW", on_close)
    root.mainloop()

    _proc.terminate()
    _proc.wait(timeout=2)
    print(f"Session saved: {log_path}")


if __name__ == '__main__':
    main()
