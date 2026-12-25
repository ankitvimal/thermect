const std = @import("std");
const config = @import("config.zig");
const fan_curve = @import("fan_curve.zig");
const nvml_mod = @import("nvml.zig");
const power_mod = @import("power.zig");

pub const version = "0.2.1";
pub const max_request_bytes: usize = 8192;

pub const Command = union(enum) {
    ping,
    status,
    reset_all,
    set_mode: config.FanMode,
    set_manual: struct {
        cpu_pct: u8,
        gpu_pct: u8,
    },
    set_curve: struct {
        cpu_curve: fan_curve.FanCurve,
        gpu_curve: fan_curve.FanCurve,
        hysteresis_c: u8,
        poll_ms: u32,
    },
    set_turbo: struct {
        enabled: bool,
        hwp_dynamic_boost: bool,
        max_perf_pct: u8,
    },
    set_gpu_oc: struct {
        core_mhz: i32,
        mem_mhz: i32,
    },
    set_rapl: struct {
        pl1_w: u32,
        pl2_w: u32,
    },
    set_undervolt: struct {
        core_mv: i32,
        cache_mv: i32,
        igpu_mv: i32,
    },
    save_profile: config.SavedProfile,
    apply_profile: NameArg,
    delete_profile: NameArg,
};

pub const NameArg = struct {
    buf: [48]u8 = [_]u8{0} ** 48,
    len: usize = 0,

    pub fn fromSlice(s: []const u8) !NameArg {
        const trimmed = std.mem.trim(u8, s, " \t\r\n");
        if (trimmed.len == 0) return error.InvalidProfileName;
        var out = NameArg{};
        out.len = @min(trimmed.len, out.buf.len);
        @memcpy(out.buf[0..out.len], trimmed[0..out.len]);
        return out;
    }

    pub fn slice(self: *const NameArg) []const u8 {
        return self.buf[0..self.len];
    }
};

pub const StatusSnapshot = struct {
    mode: config.FanMode,
    manual_cpu_pct: u8,
    manual_gpu_pct: u8,
    target_cpu_pct: u8,
    target_gpu_pct: u8,
    cpu_raw: u16,
    gpu_raw: u16,
    cpu_rpm: u16,
    gpu_rpm: u16,
    cpu_temp_c: ?f32,
    gpu_temp_c: ?f32,
    hysteresis_c: u8,
    poll_ms: u32,
    cpu_safety_temp_c: u8,
    gpu_safety_temp_c: u8,
    safety_override_active: bool,
    mock: bool,
    cpu_curve: []const fan_curve.CurvePoint,
    gpu_curve: []const fan_curve.CurvePoint,
    power: power_mod.PowerStatus,
    gpu_oc: nvml_mod.NvmlStatus,
    profiles: []const config.ProfileJson,
    warnings: []const []const u8 = &.{},
};

const RawRequest = struct {
    cmd: []const u8,
    mode: ?[]const u8 = null,
    cpu_pct: ?u8 = null,
    gpu_pct: ?u8 = null,
    cpu_curve: ?[]const fan_curve.CurvePoint = null,
    gpu_curve: ?[]const fan_curve.CurvePoint = null,
    hysteresis_c: ?u8 = null,
    poll_ms: ?u32 = null,
    enabled: ?bool = null,
    hwp_dynamic_boost: ?bool = null,
    max_perf_pct: ?u8 = null,
    core_mhz: ?i32 = null,
    mem_mhz: ?i32 = null,
    pl1_w: ?u32 = null,
    pl2_w: ?u32 = null,
    core_mv: ?i32 = null,
    cache_mv: ?i32 = null,
    igpu_mv: ?i32 = null,
    name: ?[]const u8 = null,
    manual_cpu_pct: ?u8 = null,
    manual_gpu_pct: ?u8 = null,
    turbo_enabled: ?bool = null,
    uv_core_mv: ?i32 = null,
    uv_cache_mv: ?i32 = null,
    uv_igpu_mv: ?i32 = null,
    gpu_core_oc_mhz: ?i32 = null,
    gpu_mem_oc_mhz: ?i32 = null,
};

pub fn parseRequest(allocator: std.mem.Allocator, line: []const u8) !Command {
    const trimmed = std.mem.trim(u8, line, " \t\r\n");
    if (trimmed.len == 0) return error.EmptyRequest;
    if (trimmed.len > max_request_bytes) return error.RequestTooLarge;

    const parsed = std.json.parseFromSlice(RawRequest, allocator, trimmed, .{
        .ignore_unknown_fields = true,
    }) catch return error.InvalidJson;
    defer parsed.deinit();

    const req = parsed.value;
    if (std.mem.eql(u8, req.cmd, "ping")) return .ping;
    if (std.mem.eql(u8, req.cmd, "status")) return .status;
    if (std.mem.eql(u8, req.cmd, "reset_all")) return .reset_all;

    if (std.mem.eql(u8, req.cmd, "set_mode")) {
        const mode_str = req.mode orelse return error.MissingMode;
        const mode = config.FanMode.fromString(mode_str) orelse return error.InvalidMode;
        return .{ .set_mode = mode };
    }

    if (std.mem.eql(u8, req.cmd, "set_manual")) {
        const cpu = req.cpu_pct orelse return error.MissingCpuPct;
        const gpu = req.gpu_pct orelse return error.MissingGpuPct;
        if (cpu > 100 or gpu > 100) return error.InvalidPercentage;
        return .{ .set_manual = .{ .cpu_pct = cpu, .gpu_pct = gpu } };
    }

    if (std.mem.eql(u8, req.cmd, "set_curve")) {
        const raw_cpu = req.cpu_curve orelse return error.MissingCpuCurve;
        const raw_gpu = req.gpu_curve orelse return error.MissingGpuCurve;

        const cpu_curve = try fan_curve.FanCurve.fromSlice(raw_cpu);
        const gpu_curve = try fan_curve.FanCurve.fromSlice(raw_gpu);

        const hyst = @min(req.hysteresis_c orelse 3, 20);
        const poll = std.math.clamp(req.poll_ms orelse 1000, 250, 10_000);
        return .{ .set_curve = .{
            .cpu_curve = cpu_curve,
            .gpu_curve = gpu_curve,
            .hysteresis_c = hyst,
            .poll_ms = poll,
        } };
    }

    if (std.mem.eql(u8, req.cmd, "set_turbo")) {
        const enabled = req.enabled orelse return error.MissingEnabled;
        return .{ .set_turbo = .{
            .enabled = enabled,
            .hwp_dynamic_boost = req.hwp_dynamic_boost orelse enabled,
            .max_perf_pct = std.math.clamp(req.max_perf_pct orelse 100, 20, 100),
        } };
    }

    if (std.mem.eql(u8, req.cmd, "set_gpu_oc")) {
        const core = req.core_mhz orelse return error.MissingCoreMhz;
        const mem = req.mem_mhz orelse return error.MissingMemMhz;
        if (core < 0 or core > nvml_mod.max_safe_core_mhz or mem < 0 or mem > nvml_mod.max_safe_mem_mhz) {
            return error.InvalidClockOffset;
        }
        return .{ .set_gpu_oc = .{ .core_mhz = core, .mem_mhz = mem } };
    }

    if (std.mem.eql(u8, req.cmd, "set_rapl")) {
        const pl1 = req.pl1_w orelse return error.MissingPl1;
        const pl2 = req.pl2_w orelse return error.MissingPl2;
        if (pl1 < power_mod.min_pl1_w or pl1 > power_mod.max_pl1_w or
            pl2 < power_mod.min_pl2_w or pl2 > power_mod.max_pl2_w or
            pl2 < pl1)
        {
            return error.InvalidPowerLimit;
        }
        return .{ .set_rapl = .{ .pl1_w = pl1, .pl2_w = pl2 } };
    }

    if (std.mem.eql(u8, req.cmd, "set_undervolt")) {
        const core = req.core_mv orelse return error.MissingCoreMv;
        const cache = req.cache_mv orelse core;
        const igpu = req.igpu_mv orelse 0;
        if (core > 0 or cache > 0 or igpu > 0 or
            core < power_mod.min_safe_offset_mv or
            cache < power_mod.min_safe_offset_mv or
            igpu < power_mod.min_safe_offset_mv)
        {
            return error.InvalidVoltageOffset;
        }
        return .{ .set_undervolt = .{
            .core_mv = core,
            .cache_mv = cache,
            .igpu_mv = igpu,
        } };
    }

    if (std.mem.eql(u8, req.cmd, "save_profile")) {
        const name_str = req.name orelse return error.InvalidProfileName;
        const trimmed_name = std.mem.trim(u8, name_str, " \t\r\n");
        if (trimmed_name.len == 0) return error.InvalidProfileName;

        const mode = if (req.mode) |m|
            config.FanMode.fromString(m) orelse return error.InvalidMode
        else
            .auto;
        const manual_cpu = req.manual_cpu_pct orelse 50;
        const manual_gpu = req.manual_gpu_pct orelse 50;
        if (manual_cpu > 100 or manual_gpu > 100) return error.InvalidPercentage;

        const max_perf = req.max_perf_pct orelse 100;
        if (max_perf < 20 or max_perf > 100) return error.InvalidMaxPerfPct;

        const pl1 = req.pl1_w orelse 45;
        const pl2 = req.pl2_w orelse 56;
        if (pl1 < power_mod.min_pl1_w or pl1 > power_mod.max_pl1_w or
            pl2 < power_mod.min_pl2_w or pl2 > power_mod.max_pl2_w or
            pl2 < pl1)
        {
            return error.InvalidPowerLimit;
        }

        const uv_core = req.uv_core_mv orelse 0;
        const uv_cache = req.uv_cache_mv orelse 0;
        const uv_igpu = req.uv_igpu_mv orelse 0;
        if (uv_core > 0 or uv_cache > 0 or uv_igpu > 0 or
            uv_core < power_mod.min_safe_offset_mv or
            uv_cache < power_mod.min_safe_offset_mv or
            uv_igpu < power_mod.min_safe_offset_mv)
        {
            return error.InvalidVoltageOffset;
        }

        const gpu_core = req.gpu_core_oc_mhz orelse 0;
        const gpu_mem = req.gpu_mem_oc_mhz orelse 0;
        if (gpu_core < 0 or gpu_core > nvml_mod.max_safe_core_mhz or
            gpu_mem < 0 or gpu_mem > nvml_mod.max_safe_mem_mhz)
        {
            return error.InvalidClockOffset;
        }

        var p = config.SavedProfile{
            .mode = mode,
            .manual_cpu_pct = manual_cpu,
            .manual_gpu_pct = manual_gpu,
            .turbo_enabled = req.turbo_enabled orelse true,
            .hwp_dynamic_boost = req.hwp_dynamic_boost orelse true,
            .max_perf_pct = max_perf,
            .pl1_w = pl1,
            .pl2_w = pl2,
            .uv_core_mv = uv_core,
            .uv_cache_mv = uv_cache,
            .uv_igpu_mv = uv_igpu,
            .gpu_core_oc_mhz = gpu_core,
            .gpu_mem_oc_mhz = gpu_mem,
            .hysteresis_c = @min(req.hysteresis_c orelse 3, 20),
            .poll_ms = std.math.clamp(req.poll_ms orelse 1000, 250, 10_000),
        };
        if (req.cpu_curve != null or req.gpu_curve != null) {
            const raw_cpu = req.cpu_curve orelse return error.MissingCpuCurve;
            const raw_gpu = req.gpu_curve orelse return error.MissingGpuCurve;
            p.cpu_curve = try fan_curve.FanCurve.fromSlice(raw_cpu);
            p.gpu_curve = try fan_curve.FanCurve.fromSlice(raw_gpu);
            p.has_curves = true;
        }
        p.setName(trimmed_name);
        return .{ .save_profile = p };
    }

    if (std.mem.eql(u8, req.cmd, "apply_profile")) {
        const name_str = req.name orelse return error.InvalidProfileName;
        return .{ .apply_profile = try NameArg.fromSlice(name_str) };
    }

    if (std.mem.eql(u8, req.cmd, "delete_profile")) {
        const name_str = req.name orelse return error.InvalidProfileName;
        return .{ .delete_profile = try NameArg.fromSlice(name_str) };
    }

    return error.UnknownCommand;
}

pub fn writeError(writer: anytype, err_name: []const u8) !void {
    try std.json.stringify(.{
        .ok = false,
        .@"error" = err_name,
    }, .{}, writer);
    try writer.writeByte('\n');
}

pub fn writePong(writer: anytype) !void {
    try std.json.stringify(.{
        .ok = true,
        .pong = true,
        .version = version,
    }, .{}, writer);
    try writer.writeByte('\n');
}

pub fn writeStatus(writer: anytype, status: StatusSnapshot) !void {
    try std.json.stringify(.{
        .ok = true,
        .version = version,
        .mode = status.mode.asString(),
        .manual_cpu_pct = status.manual_cpu_pct,
        .manual_gpu_pct = status.manual_gpu_pct,
        .target_cpu_pct = status.target_cpu_pct,
        .target_gpu_pct = status.target_gpu_pct,
        .cpu_raw = status.cpu_raw,
        .gpu_raw = status.gpu_raw,
        .cpu_rpm = status.cpu_rpm,
        .gpu_rpm = status.gpu_rpm,
        .cpu_temp_c = status.cpu_temp_c,
        .gpu_temp_c = status.gpu_temp_c,
        .hysteresis_c = status.hysteresis_c,
        .poll_ms = status.poll_ms,
        .cpu_safety_temp_c = status.cpu_safety_temp_c,
        .gpu_safety_temp_c = status.gpu_safety_temp_c,
        .safety_override_active = status.safety_override_active,
        .mock = status.mock,
        .cpu_curve = status.cpu_curve,
        .gpu_curve = status.gpu_curve,
        .power = .{
            .turbo_enabled = status.power.turbo_enabled,
            .hwp_dynamic_boost = status.power.hwp_dynamic_boost,
            .max_perf_pct = status.power.max_perf_pct,
            .pl1_w = status.power.pl1_w,
            .pl2_w = status.power.pl2_w,
            .pkg_power_w = status.power.pkg_power_w,
            .core_power_w = status.power.core_power_w,
            .uncore_power_w = status.power.uncore_power_w,
            .dram_power_w = status.power.dram_power_w,
            .core_voltage_v = status.power.core_voltage_v,
            .est_current_a = status.power.est_current_a,
            .cpu_freq_mhz = status.power.cpu_freq_mhz,
            .undervolt_supported = status.power.undervolt_supported,
            .undervolt_locked = status.power.undervolt_locked,
            .uv_core_mv = status.power.offsets.core_mv,
            .uv_cache_mv = status.power.offsets.cache_mv,
            .uv_igpu_mv = status.power.offsets.igpu_mv,
        },
        .gpu_oc = .{
            .available = status.gpu_oc.available,
            .core_offset_mhz = status.gpu_oc.core_offset_mhz,
            .mem_offset_mhz = status.gpu_oc.mem_offset_mhz,
            .core_min_mhz = status.gpu_oc.core_min_mhz,
            .core_max_mhz = status.gpu_oc.core_max_mhz,
            .mem_min_mhz = status.gpu_oc.mem_min_mhz,
            .mem_max_mhz = status.gpu_oc.mem_max_mhz,
            .graphics_clock_mhz = status.gpu_oc.graphics_clock_mhz,
            .mem_clock_mhz = status.gpu_oc.mem_clock_mhz,
        },
        .profiles = status.profiles,
        .warnings = status.warnings,
    }, .{}, writer);
    try writer.writeByte('\n');
}

test "parse valid and invalid IPC commands" {
    const alloc = std.testing.allocator;

    const ping = try parseRequest(alloc, "{\"cmd\":\"ping\"}\n");
    try std.testing.expect(ping == .ping);

    const mode = try parseRequest(alloc, "{\"cmd\":\"set_mode\",\"mode\":\"turbo\"}");
    try std.testing.expectEqual(config.FanMode.turbo, mode.set_mode);

    const manual = try parseRequest(alloc, "{\"cmd\":\"set_manual\",\"cpu_pct\":65,\"gpu_pct\":80}");
    try std.testing.expectEqual(@as(u8, 65), manual.set_manual.cpu_pct);
    try std.testing.expectEqual(@as(u8, 80), manual.set_manual.gpu_pct);

    const turbo = try parseRequest(alloc, "{\"cmd\":\"set_turbo\",\"enabled\":true,\"hwp_dynamic_boost\":true,\"max_perf_pct\":95}");
    try std.testing.expect(turbo.set_turbo.enabled);
    try std.testing.expectEqual(@as(u8, 95), turbo.set_turbo.max_perf_pct);

    const oc = try parseRequest(alloc, "{\"cmd\":\"set_gpu_oc\",\"core_mhz\":120,\"mem_mhz\":350}");
    try std.testing.expectEqual(@as(i32, 120), oc.set_gpu_oc.core_mhz);
    try std.testing.expectEqual(@as(i32, 350), oc.set_gpu_oc.mem_mhz);

    const uv = try parseRequest(alloc, "{\"cmd\":\"set_undervolt\",\"core_mv\":-80,\"cache_mv\":-80,\"igpu_mv\":-40}");
    try std.testing.expectEqual(@as(i32, -80), uv.set_undervolt.core_mv);

    try std.testing.expectError(
        error.InvalidVoltageOffset,
        parseRequest(alloc, "{\"cmd\":\"set_undervolt\",\"core_mv\":25,\"cache_mv\":0,\"igpu_mv\":0}"),
    );
    try std.testing.expectError(
        error.InvalidClockOffset,
        parseRequest(alloc, "{\"cmd\":\"set_gpu_oc\",\"core_mhz\":900,\"mem_mhz\":0}"),
    );
    try std.testing.expectError(
        error.InvalidPercentage,
        parseRequest(alloc, "{\"cmd\":\"set_manual\",\"cpu_pct\":120,\"gpu_pct\":50}"),
    );
    try std.testing.expectError(
        error.UnknownCommand,
        parseRequest(alloc, "{\"cmd\":\"explode\"}"),
    );
}

test "protocol fuzz and boundary validation" {
    const alloc = std.testing.allocator;

    try std.testing.expectError(error.EmptyRequest, parseRequest(alloc, "   \r\n  "));
    try std.testing.expectError(error.InvalidJson, parseRequest(alloc, "{broken"));
    try std.testing.expectError(error.InvalidJson, parseRequest(alloc, "{\"cmd\":\"set_manual\",\"cpu_pct\":\"fast\",\"gpu_pct\":50}"));

    // Oversized request rejected.
    var big: [max_request_bytes + 128]u8 = undefined;
    @memset(&big, 'a');
    try std.testing.expectError(error.RequestTooLarge, parseRequest(alloc, &big));

    // Boundary checks.
    _ = try parseRequest(alloc, "{\"cmd\":\"set_gpu_oc\",\"core_mhz\":0,\"mem_mhz\":0}");
    _ = try parseRequest(alloc, "{\"cmd\":\"set_gpu_oc\",\"core_mhz\":300,\"mem_mhz\":800}");
    try std.testing.expectError(error.InvalidClockOffset, parseRequest(alloc, "{\"cmd\":\"set_gpu_oc\",\"core_mhz\":-1,\"mem_mhz\":0}"));
    try std.testing.expectError(error.InvalidClockOffset, parseRequest(alloc, "{\"cmd\":\"set_gpu_oc\",\"core_mhz\":301,\"mem_mhz\":0}"));
    try std.testing.expectError(error.InvalidClockOffset, parseRequest(alloc, "{\"cmd\":\"set_gpu_oc\",\"core_mhz\":0,\"mem_mhz\":801}"));

    _ = try parseRequest(alloc, "{\"cmd\":\"set_undervolt\",\"core_mv\":-160,\"cache_mv\":-160,\"igpu_mv\":-160}");
    try std.testing.expectError(error.InvalidVoltageOffset, parseRequest(alloc, "{\"cmd\":\"set_undervolt\",\"core_mv\":-161,\"cache_mv\":0,\"igpu_mv\":0}"));
    try std.testing.expectError(error.InvalidVoltageOffset, parseRequest(alloc, "{\"cmd\":\"set_undervolt\",\"core_mv\":0,\"cache_mv\":1,\"igpu_mv\":0}"));

    _ = try parseRequest(alloc, "{\"cmd\":\"set_rapl\",\"pl1_w\":15,\"pl2_w\":20}");
    _ = try parseRequest(alloc, "{\"cmd\":\"set_rapl\",\"pl1_w\":65,\"pl2_w\":75}");
    try std.testing.expectError(error.InvalidPowerLimit, parseRequest(alloc, "{\"cmd\":\"set_rapl\",\"pl1_w\":14,\"pl2_w\":20}"));
    try std.testing.expectError(error.InvalidPowerLimit, parseRequest(alloc, "{\"cmd\":\"set_rapl\",\"pl1_w\":66,\"pl2_w\":75}"));
    try std.testing.expectError(error.InvalidPowerLimit, parseRequest(alloc, "{\"cmd\":\"set_rapl\",\"pl1_w\":45,\"pl2_w\":19}"));
    try std.testing.expectError(error.InvalidPowerLimit, parseRequest(alloc, "{\"cmd\":\"set_rapl\",\"pl1_w\":45,\"pl2_w\":76}"));
    try std.testing.expectError(error.InvalidPowerLimit, parseRequest(alloc, "{\"cmd\":\"set_rapl\",\"pl1_w\":50,\"pl2_w\":40}"));

    try std.testing.expectError(error.InvalidProfileName, parseRequest(alloc, "{\"cmd\":\"save_profile\",\"name\":\"   \"}"));
    try std.testing.expectError(error.InvalidProfileName, parseRequest(alloc, "{\"cmd\":\"apply_profile\",\"name\":\"\"}"));
    try std.testing.expectError(error.InvalidVoltageOffset, parseRequest(alloc, "{\"cmd\":\"save_profile\",\"name\":\"BadUV\",\"uv_core_mv\":10}"));
    try std.testing.expectError(error.InvalidClockOffset, parseRequest(alloc, "{\"cmd\":\"save_profile\",\"name\":\"BadOC\",\"gpu_core_oc_mhz\":999}"));
    try std.testing.expectError(error.InvalidMode, parseRequest(alloc, "{\"cmd\":\"save_profile\",\"name\":\"BadMode\",\"mode\":\"warp\"}"));
    const long_name = try parseRequest(
        alloc,
        "{\"cmd\":\"save_profile\",\"name\":\"ThisProfileNameIsDeliberatelyWayLongerThanFortyEightCharacters\"}",
    );
    try std.testing.expectEqual(@as(usize, 48), long_name.save_profile.name_len);
}
