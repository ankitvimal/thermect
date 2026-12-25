const std = @import("std");

const path_no_turbo = "/sys/devices/system/cpu/intel_pstate/no_turbo";
const path_hwp_boost = "/sys/devices/system/cpu/intel_pstate/hwp_dynamic_boost";
const path_max_perf_pct = "/sys/devices/system/cpu/intel_pstate/max_perf_pct";
const path_rapl_pkg_energy = "/sys/class/powercap/intel-rapl/intel-rapl:0/energy_uj";
const path_rapl_pkg_max = "/sys/class/powercap/intel-rapl/intel-rapl:0/max_energy_range_uj";
const path_rapl_core_energy = "/sys/class/powercap/intel-rapl/intel-rapl:0/intel-rapl:0:0/energy_uj";
const path_rapl_core_max = "/sys/class/powercap/intel-rapl/intel-rapl:0/intel-rapl:0:0/max_energy_range_uj";
const path_rapl_uncore_energy = "/sys/class/powercap/intel-rapl/intel-rapl:0/intel-rapl:0:1/energy_uj";
const path_rapl_uncore_max = "/sys/class/powercap/intel-rapl/intel-rapl:0/intel-rapl:0:1/max_energy_range_uj";
const path_rapl_dram_energy = "/sys/class/powercap/intel-rapl/intel-rapl:0/intel-rapl:0:2/energy_uj";
const path_rapl_dram_max = "/sys/class/powercap/intel-rapl/intel-rapl:0/intel-rapl:0:2/max_energy_range_uj";
const path_rapl_pl1 = "/sys/class/powercap/intel-rapl/intel-rapl:0/constraint_0_power_limit_uw";
const path_rapl_pl2 = "/sys/class/powercap/intel-rapl/intel-rapl:0/constraint_1_power_limit_uw";
const path_msr_cpu0 = "/dev/cpu/0/msr";
const path_cpu0_freq = "/sys/devices/system/cpu/cpufreq/policy0/scaling_cur_freq";

const msr_oc_mailbox: u64 = 0x150;
const msr_flex_ratio: u64 = 0x194;
const msr_perf_status: u64 = 0x198;

pub const min_safe_offset_mv: i32 = -160;
pub const max_safe_offset_mv: i32 = 0;

pub const min_pl1_w: u32 = 15;
pub const max_pl1_w: u32 = 65;
pub const min_pl2_w: u32 = 20;
pub const max_pl2_w: u32 = 75;

pub const UndervoltOffsets = struct {
    core_mv: i32 = 0,
    cache_mv: i32 = 0,
    igpu_mv: i32 = 0,
};

pub const PowerStatus = struct {
    turbo_enabled: bool = true,
    hwp_dynamic_boost: bool = true,
    max_perf_pct: u8 = 100,

    pl1_w: u32 = 45,
    pl2_w: u32 = 56,
    pkg_power_w: ?f32 = null,
    core_power_w: ?f32 = null,
    uncore_power_w: ?f32 = null,
    dram_power_w: ?f32 = null,
    core_voltage_v: ?f32 = null,
    est_current_a: ?f32 = null,
    cpu_freq_mhz: ?u32 = null,

    undervolt_supported: bool = false,
    undervolt_locked: bool = false,
    offsets: UndervoltOffsets = .{},
};

pub const PowerController = struct {
    mock: bool = false,
    msr_fd: ?std.posix.fd_t = null,
    undervolt_supported: bool = false,
    undervolt_locked: bool = false,
    undervolt_applied: bool = false,

    prev_ms: i64 = 0,
    prev_pkg_uj: ?u64 = null,
    prev_core_uj: ?u64 = null,
    prev_uncore_uj: ?u64 = null,
    prev_dram_uj: ?u64 = null,
    max_pkg_uj: ?u64 = null,
    max_core_uj: ?u64 = null,
    max_uncore_uj: ?u64 = null,
    max_dram_uj: ?u64 = null,

    cached: PowerStatus = .{},

    pub fn init(mock: bool) PowerController {
        var self = PowerController{ .mock = mock };
        if (mock) {
            self.undervolt_supported = true;
            self.undervolt_locked = false;
            self.cached = .{
                .turbo_enabled = true,
                .hwp_dynamic_boost = true,
                .max_perf_pct = 100,
                .pl1_w = 45,
                .pl2_w = 56,
                .pkg_power_w = 22.4,
                .core_power_w = 16.2,
                .uncore_power_w = 1.8,
                .dram_power_w = 2.6,
                .core_voltage_v = 1.04,
                .est_current_a = 15.6,
                .cpu_freq_mhz = 3400,
                .undervolt_supported = true,
                .undervolt_locked = false,
                .offsets = .{},
            };
            return self;
        }

        // Probe MSR access and OC Lock bit safely (read-only check first).
        if (std.posix.open(path_msr_cpu0, .{ .ACCMODE = .RDWR, .CLOEXEC = true }, 0)) |fd| {
            self.msr_fd = fd;
            self.undervolt_supported = true;
            if (readMsr(fd, msr_flex_ratio)) |flex| {
                // Bit 20 is OC_LOCK on Intel Haswell/Skylake/Coffee Lake.
                self.undervolt_locked = ((flex >> 20) & 1) == 1;
            } else |_| {}
            if (!self.undervolt_locked) {
                self.cached.offsets = self.readUndervoltOffsets() catch .{};
            }
        } else |_| {
            self.undervolt_supported = false;
            self.undervolt_locked = true;
        }

        self.max_pkg_uj = readSysfsU64(path_rapl_pkg_max);
        self.max_core_uj = readSysfsU64(path_rapl_core_max);
        self.max_uncore_uj = readSysfsU64(path_rapl_uncore_max);
        self.max_dram_uj = readSysfsU64(path_rapl_dram_max);

        self.cached.undervolt_supported = self.undervolt_supported;
        self.cached.undervolt_locked = self.undervolt_locked;
        return self;
    }

    pub fn deinit(self: *PowerController) void {
        if (self.undervolt_applied) {
            self.resetUndervolt();
        }
        if (self.msr_fd) |fd| {
            std.posix.close(fd);
            self.msr_fd = null;
        }
    }

    pub fn sample(self: *PowerController, now_ms: i64) PowerStatus {
        if (self.mock) {
            // Reflect slight realistic fluctuation based on Turbo/offset state.
            const turbo_scale: f32 = if (self.cached.turbo_enabled) 1.0 else 0.58;
            const uv_saving: f32 = @as(f32, @floatFromInt(-self.cached.offsets.core_mv)) * 0.0025;
            const v_core = std.math.clamp(1.06 * (if (self.cached.turbo_enabled) @as(f32, 1.0) else @as(f32, 0.86)) - uv_saving, 0.72, 1.35);
            const p_core = @max(4.0, (16.5 * turbo_scale) * (v_core / 1.06));
            self.cached.core_voltage_v = v_core;
            self.cached.core_power_w = p_core;
            self.cached.pkg_power_w = p_core + 5.8;
            self.cached.uncore_power_w = 1.8;
            self.cached.dram_power_w = 2.6;
            self.cached.est_current_a = p_core / v_core;
            self.cached.cpu_freq_mhz = if (self.cached.turbo_enabled)
                @intCast(@as(u32, self.cached.max_perf_pct) * 39)
            else
                2300;
            return self.cached;
        }

        if (readSysfsU32(path_no_turbo)) |v| {
            self.cached.turbo_enabled = (v == 0);
        }
        if (readSysfsU32(path_hwp_boost)) |v| {
            self.cached.hwp_dynamic_boost = (v != 0);
        }
        if (readSysfsU32(path_max_perf_pct)) |v| {
            self.cached.max_perf_pct = @intCast(std.math.clamp(v, 10, 100));
        }
        if (readSysfsU64(path_rapl_pl1)) |uw| {
            self.cached.pl1_w = @intCast(@divTrunc(uw, 1_000_000));
        }
        if (readSysfsU64(path_rapl_pl2)) |uw| {
            self.cached.pl2_w = @intCast(@divTrunc(uw, 1_000_000));
        }
        if (readSysfsU64(path_cpu0_freq)) |khz| {
            self.cached.cpu_freq_mhz = @intCast(@divTrunc(khz, 1000));
        }

        const pkg_uj = readSysfsU64(path_rapl_pkg_energy);
        const core_uj = readSysfsU64(path_rapl_core_energy);
        const uncore_uj = readSysfsU64(path_rapl_uncore_energy);
        const dram_uj = readSysfsU64(path_rapl_dram_energy);

        if (self.prev_ms > 0 and (now_ms - self.prev_ms) >= 200) {
            const dt_s: f32 = @as(f32, @floatFromInt(now_ms - self.prev_ms)) / 1000.0;
            if (energyDeltaWatts(self.prev_pkg_uj, pkg_uj, self.max_pkg_uj, dt_s, 160.0)) |w| {
                self.cached.pkg_power_w = w;
            }
            if (energyDeltaWatts(self.prev_core_uj, core_uj, self.max_core_uj, dt_s, 120.0)) |w| {
                self.cached.core_power_w = w;
            }
            if (energyDeltaWatts(self.prev_uncore_uj, uncore_uj, self.max_uncore_uj, dt_s, 60.0)) |w| {
                self.cached.uncore_power_w = w;
            }
            if (energyDeltaWatts(self.prev_dram_uj, dram_uj, self.max_dram_uj, dt_s, 40.0)) |w| {
                self.cached.dram_power_w = w;
            }
            self.prev_ms = now_ms;
            self.prev_pkg_uj = pkg_uj;
            self.prev_core_uj = core_uj;
            self.prev_uncore_uj = uncore_uj;
            self.prev_dram_uj = dram_uj;
        } else if (self.prev_ms == 0) {
            self.prev_ms = now_ms;
            self.prev_pkg_uj = pkg_uj;
            self.prev_core_uj = core_uj;
            self.prev_uncore_uj = uncore_uj;
            self.prev_dram_uj = dram_uj;
        }

        if (self.msr_fd) |fd| {
            if (readMsr(fd, msr_perf_status)) |perf| {
                const raw_vid: u16 = @truncate((perf >> 32) & 0xFFFF);
                if (raw_vid > 0) {
                    const v: f32 = @as(f32, @floatFromInt(raw_vid)) / 8192.0;
                    if (v >= 0.4 and v <= 1.65) {
                        self.cached.core_voltage_v = v;
                    }
                }
            } else |_| {}
            if (!self.undervolt_locked) {
                if (self.readUndervoltOffsets()) |offs| {
                    self.cached.offsets = offs;
                } else |_| {}
            }
        }

        if (self.cached.core_power_w != null and self.cached.core_voltage_v != null and self.cached.core_voltage_v.? > 0.3) {
            self.cached.est_current_a = self.cached.core_power_w.? / self.cached.core_voltage_v.?;
        }

        self.cached.undervolt_supported = self.undervolt_supported;
        self.cached.undervolt_locked = self.undervolt_locked;
        return self.cached;
    }

    pub fn setTurbo(self: *PowerController, enabled: bool, hwp_dynamic_boost: bool, max_perf_pct: u8) !void {
        const pct = std.math.clamp(max_perf_pct, 20, 100);
        if (self.mock) {
            self.cached.turbo_enabled = enabled;
            self.cached.hwp_dynamic_boost = hwp_dynamic_boost;
            self.cached.max_perf_pct = pct;
            return;
        }

        try writeSysfsString(path_no_turbo, if (enabled) "0" else "1");
        writeSysfsString(path_hwp_boost, if (hwp_dynamic_boost) "1" else "0") catch {};
        var buf: [16]u8 = undefined;
        const pct_str = try std.fmt.bufPrint(&buf, "{d}", .{pct});
        writeSysfsString(path_max_perf_pct, pct_str) catch {};

        self.cached.turbo_enabled = enabled;
        self.cached.hwp_dynamic_boost = hwp_dynamic_boost;
        self.cached.max_perf_pct = pct;
    }

    pub fn setRaplLimits(self: *PowerController, pl1_w: u32, pl2_w: u32) !void {
        const c_pl1 = std.math.clamp(pl1_w, min_pl1_w, max_pl1_w);
        const c_pl2 = std.math.clamp(@max(pl2_w, c_pl1), min_pl2_w, max_pl2_w);

        if (self.mock) {
            self.cached.pl1_w = c_pl1;
            self.cached.pl2_w = c_pl2;
            return;
        }

        var b1: [32]u8 = undefined;
        const s1 = try std.fmt.bufPrint(&b1, "{d}", .{@as(u64, c_pl1) * 1_000_000});
        try writeSysfsString(path_rapl_pl1, s1);

        var b2: [32]u8 = undefined;
        const s2 = try std.fmt.bufPrint(&b2, "{d}", .{@as(u64, c_pl2) * 1_000_000});
        writeSysfsString(path_rapl_pl2, s2) catch {};

        self.cached.pl1_w = c_pl1;
        self.cached.pl2_w = c_pl2;
    }

    pub fn setUndervolt(self: *PowerController, core_mv: i32, cache_mv: i32, igpu_mv: i32) !void {
        const c_core = std.math.clamp(core_mv, min_safe_offset_mv, max_safe_offset_mv);
        const c_cache = std.math.clamp(cache_mv, min_safe_offset_mv, max_safe_offset_mv);
        const c_igpu = std.math.clamp(igpu_mv, min_safe_offset_mv, max_safe_offset_mv);

        if (self.mock) {
            self.cached.offsets = .{
                .core_mv = c_core,
                .cache_mv = c_cache,
                .igpu_mv = c_igpu,
            };
            self.undervolt_applied = (c_core != 0 or c_cache != 0 or c_igpu != 0);
            return;
        }

        if (!self.undervolt_supported) return error.MsrUnavailable;
        if (self.undervolt_locked) return error.UndervoltLocked;
        const fd = self.msr_fd orelse return error.MsrUnavailable;

        const prev = self.cached.offsets;
        writePlaneOffset(fd, 0, c_core) catch |err| {
            if (err == error.UndervoltLocked) {
                self.undervolt_locked = true;
                self.cached.undervolt_locked = true;
            }
            return err;
        }; // Core
        writePlaneOffset(fd, 2, c_cache) catch |err| {
            if (err == error.UndervoltLocked) {
                self.undervolt_locked = true;
                self.cached.undervolt_locked = true;
            } else {
                writePlaneOffset(fd, 0, prev.core_mv) catch {};
            }
            return err;
        }; // Cache
        writePlaneOffset(fd, 1, c_igpu) catch |err| {
            if (err == error.UndervoltLocked) {
                self.undervolt_locked = true;
                self.cached.undervolt_locked = true;
            } else {
                writePlaneOffset(fd, 2, prev.cache_mv) catch {};
                writePlaneOffset(fd, 0, prev.core_mv) catch {};
            }
            return err;
        }; // Intel GPU / Uncore

        self.cached.offsets = .{
            .core_mv = c_core,
            .cache_mv = c_cache,
            .igpu_mv = c_igpu,
        };
        self.undervolt_applied = (c_core != 0 or c_cache != 0 or c_igpu != 0);
    }

    pub fn resetUndervolt(self: *PowerController) void {
        if (self.mock) {
            self.cached.offsets = .{};
            self.undervolt_applied = false;
            return;
        }
        if (self.undervolt_locked) return;
        const fd = self.msr_fd orelse return;
        writePlaneOffset(fd, 0, 0) catch {};
        writePlaneOffset(fd, 2, 0) catch {};
        writePlaneOffset(fd, 1, 0) catch {};
        self.cached.offsets = .{};
        self.undervolt_applied = false;
    }

    fn readUndervoltOffsets(self: *const PowerController) !UndervoltOffsets {
        const fd = self.msr_fd orelse return error.MsrUnavailable;
        return .{
            .core_mv = try readPlaneOffset(fd, 0),
            .igpu_mv = try readPlaneOffset(fd, 1),
            .cache_mv = try readPlaneOffset(fd, 2),
        };
    }
};

pub fn encodeOffsetMv(mv: i32) u64 {
    const clamped = std.math.clamp(mv, min_safe_offset_mv, max_safe_offset_mv);
    const units: i32 = @intFromFloat(@round(@as(f32, @floatFromInt(clamped)) * 1.024));
    const signed11: i11 = @intCast(std.math.clamp(units, -1024, 1023));
    const bits: u11 = @bitCast(signed11);
    return @as(u64, bits) << 21;
}

pub fn decodeOffsetMv(raw: u64) i32 {
    const bits: u11 = @truncate((raw >> 21) & 0x7FF);
    const signed11: i11 = @bitCast(bits);
    return @intFromFloat(@round(@as(f32, @floatFromInt(signed11)) / 1.024));
}

pub fn buildMailboxReadCmd(plane: u64) u64 {
    return (0x80000010 | (plane << 8)) << 32;
}

pub fn buildMailboxWriteCmd(plane: u64, mv: i32) u64 {
    return ((0x80000011 | (plane << 8)) << 32) | encodeOffsetMv(mv);
}

fn waitMailboxReady(fd: std.posix.fd_t) !u64 {
    var attempts: usize = 0;
    while (attempts < 16) : (attempts += 1) {
        const raw = try readMsr(fd, msr_oc_mailbox);
        if ((raw >> 63) == 0) {
            return raw;
        }
    }
    return error.UndervoltLocked;
}

fn readPlaneOffset(fd: std.posix.fd_t, plane: u64) !i32 {
    try writeMsr(fd, msr_oc_mailbox, buildMailboxReadCmd(plane));
    const raw = try waitMailboxReady(fd);
    const status_code: u8 = @truncate((raw >> 32) & 0xFF);
    if (status_code != 0) {
        return error.UndervoltLocked;
    }
    return decodeOffsetMv(raw);
}

fn writePlaneOffset(fd: std.posix.fd_t, plane: u64, mv: i32) !void {
    try writeMsr(fd, msr_oc_mailbox, buildMailboxWriteCmd(plane, mv));
    const resp = try waitMailboxReady(fd);
    const status_code: u8 = @truncate((resp >> 32) & 0xFF);
    if (status_code != 0) {
        return error.UndervoltLocked;
    }
    const readback = try readPlaneOffset(fd, plane);
    if (@abs(readback - mv) > 4) {
        return error.UndervoltLocked;
    }
}

fn readMsr(fd: std.posix.fd_t, reg: u64) !u64 {
    var buf: [8]u8 = undefined;
    const n = try std.posix.pread(fd, &buf, reg);
    if (n != 8) return error.ShortRead;
    return std.mem.readInt(u64, &buf, .little);
}

fn writeMsr(fd: std.posix.fd_t, reg: u64, value: u64) !void {
    var buf: [8]u8 = undefined;
    std.mem.writeInt(u64, &buf, value, .little);
    const n = try std.posix.pwrite(fd, &buf, reg);
    if (n != 8) return error.ShortWrite;
}

fn energyDeltaWatts(prev_opt: ?u64, cur_opt: ?u64, max_range_opt: ?u64, dt_s: f32, max_watts: f32) ?f32 {
    const prev = prev_opt orelse return null;
    const cur = cur_opt orelse return null;
    if (dt_s <= 0.0) return null;
    const raw_delta: u64 = if (cur >= prev)
        cur - prev
    else if (max_range_opt) |max_range| blk: {
        if (max_range <= prev or cur > max_range) return null;
        break :blk (max_range - prev) + cur;
    } else {
        return null;
    };
    const duj: f64 = @floatFromInt(raw_delta);
    const watts: f32 = @floatCast((duj / 1_000_000.0) / @as(f64, dt_s));
    if (watts < 0.0 or watts > max_watts) return null;
    return watts;
}

fn readSysfsU32(path: []const u8) ?u32 {
    const v = readSysfsU64(path) orelse return null;
    return @intCast(@min(v, std.math.maxInt(u32)));
}

fn readSysfsU64(path: []const u8) ?u64 {
    const file = std.fs.openFileAbsolute(path, .{}) catch return null;
    defer file.close();
    var buf: [64]u8 = undefined;
    const n = file.readAll(&buf) catch return null;
    const trimmed = std.mem.trim(u8, buf[0..n], " \t\r\n");
    return std.fmt.parseInt(u64, trimmed, 10) catch null;
}

fn writeSysfsString(path: []const u8, value: []const u8) !void {
    const file = try std.fs.openFileAbsolute(path, .{ .mode = .write_only });
    defer file.close();
    try file.writeAll(value);
}

test "MSR voltage offset encode/decode round-trip and safety clamp" {
    for ([_]i32{ 0, -25, -50, -80, -100, -125, -160 }) |mv| {
        const enc = encodeOffsetMv(mv);
        const dec = decodeOffsetMv(enc);
        try std.testing.expect(@abs(dec - mv) <= 1);
    }
    // Positive overvolt MUST clamp to 0 mV.
    try std.testing.expectEqual(@as(i32, 0), decodeOffsetMv(encodeOffsetMv(50)));
    // Extreme undervolt MUST clamp to -160 mV.
    try std.testing.expect(@abs(decodeOffsetMv(encodeOffsetMv(-500)) - (-160)) <= 1);
    // Verify exact Intel MSR 0x150 OC Mailbox 64-bit command layout (cmd in [63:32], offset in [31:21]).
    try std.testing.expectEqual(@as(u64, 0x80000010_00000000), buildMailboxReadCmd(0));
    try std.testing.expectEqual(@as(u64, 0x80000210_00000000), buildMailboxReadCmd(2));
    try std.testing.expectEqual(@as(u64, 0x80000011_F1E00000), buildMailboxWriteCmd(0, -110));
    try std.testing.expectEqual(@as(u64, 0x80000211_F1E00000), buildMailboxWriteCmd(2, -110));
    // Positive offset in write cmd must encode 0 mV payload.
    try std.testing.expectEqual(@as(u64, 0x80000011_00000000), buildMailboxWriteCmd(0, 50));
}

test "mock power controller turbo, RAPL, and undervolt" {
    var pc = PowerController.init(true);
    defer pc.deinit();

    try pc.setTurbo(false, false, 80);
    try pc.setRaplLimits(35, 45);
    try pc.setUndervolt(-80, -80, -40);
    const st = pc.sample(1000);
    try std.testing.expect(!st.turbo_enabled);
    try std.testing.expectEqual(@as(u8, 80), st.max_perf_pct);
    try std.testing.expectEqual(@as(u32, 35), st.pl1_w);
    try std.testing.expectEqual(@as(i32, -80), st.offsets.core_mv);
}

test "MSR extreme clamps, RAPL ordering, and energyDeltaWatts edge cases" {
    // Full sweep 0..-160 mV in 5 mV steps.
    var mv: i32 = 0;
    while (mv >= -160) : (mv -= 5) {
        const dec = decodeOffsetMv(encodeOffsetMv(mv));
        try std.testing.expect(@abs(dec - mv) <= 1);
    }
    try std.testing.expectEqual(@as(i32, 0), decodeOffsetMv(encodeOffsetMv(std.math.maxInt(i32))));
    try std.testing.expect(@abs(decodeOffsetMv(encodeOffsetMv(std.math.minInt(i32))) - (-160)) <= 1);

    // Energy delta edge cases: null, dt=0, counter wraparound (with & without max range), spike >max_watts.
    try std.testing.expect(energyDeltaWatts(null, 1000, null, 1.0, 160.0) == null);
    try std.testing.expect(energyDeltaWatts(1000, null, null, 1.0, 160.0) == null);
    try std.testing.expect(energyDeltaWatts(1000, 2000, null, 0.0, 160.0) == null);
    try std.testing.expect(energyDeltaWatts(5000, 1000, null, 1.0, 160.0) == null);
    try std.testing.expect(energyDeltaWatts(0, 300_000_000, null, 1.0, 160.0) == null);
    const wrapped = energyDeltaWatts(95_000_000, 15_000_000, 100_000_000, 1.0, 160.0).?;
    try std.testing.expect(@abs(wrapped - 20.0) < 0.01);
    const w = energyDeltaWatts(1_000_000, 26_000_000, null, 1.0, 160.0).?;
    try std.testing.expect(@abs(w - 25.0) < 0.01);

    // PL2 must never drop below PL1; turbo pct clamped to 20..100.
    var pc = PowerController.init(true);
    defer pc.deinit();
    try pc.setRaplLimits(50, 20);
    try std.testing.expectEqual(@as(u32, 50), pc.cached.pl1_w);
    try std.testing.expectEqual(@as(u32, 50), pc.cached.pl2_w);
    try pc.setTurbo(true, true, 5);
    try std.testing.expectEqual(@as(u8, 20), pc.cached.max_perf_pct);
    try pc.setTurbo(true, true, 200);
    try std.testing.expectEqual(@as(u8, 100), pc.cached.max_perf_pct);
}
