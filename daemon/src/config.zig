const std = @import("std");
const fan_curve = @import("fan_curve.zig");

pub const max_profiles: usize = 16;

pub const FanMode = enum {
    auto,
    manual,
    turbo,
    curve,

    pub fn fromString(s: []const u8) ?FanMode {
        if (std.mem.eql(u8, s, "auto")) return .auto;
        if (std.mem.eql(u8, s, "manual")) return .manual;
        if (std.mem.eql(u8, s, "turbo")) return .turbo;
        if (std.mem.eql(u8, s, "curve")) return .curve;
        return null;
    }

    pub fn asString(self: FanMode) []const u8 {
        return switch (self) {
            .auto => "auto",
            .manual => "manual",
            .turbo => "turbo",
            .curve => "curve",
        };
    }
};

pub const ProfileJson = struct {
    name: []const u8,
    mode: []const u8 = "auto",
    manual_cpu_pct: u8 = 50,
    manual_gpu_pct: u8 = 50,
    turbo_enabled: bool = true,
    hwp_dynamic_boost: bool = true,
    max_perf_pct: u8 = 100,
    pl1_w: u32 = 45,
    pl2_w: u32 = 56,
    uv_core_mv: i32 = 0,
    uv_cache_mv: i32 = 0,
    uv_igpu_mv: i32 = 0,
    gpu_core_oc_mhz: i32 = 0,
    gpu_mem_oc_mhz: i32 = 0,
    cpu_curve: []const fan_curve.CurvePoint = &.{},
    gpu_curve: []const fan_curve.CurvePoint = &.{},
    hysteresis_c: ?u8 = null,
    poll_ms: ?u32 = null,
};

pub const SavedProfile = struct {
    name_buf: [48]u8 = [_]u8{0} ** 48,
    name_len: usize = 0,
    mode: FanMode = .auto,
    manual_cpu_pct: u8 = 50,
    manual_gpu_pct: u8 = 50,
    turbo_enabled: bool = true,
    hwp_dynamic_boost: bool = true,
    max_perf_pct: u8 = 100,
    pl1_w: u32 = 45,
    pl2_w: u32 = 56,
    uv_core_mv: i32 = 0,
    uv_cache_mv: i32 = 0,
    uv_igpu_mv: i32 = 0,
    gpu_core_oc_mhz: i32 = 0,
    gpu_mem_oc_mhz: i32 = 0,
    has_curves: bool = false,
    cpu_curve: fan_curve.FanCurve = .{},
    gpu_curve: fan_curve.FanCurve = .{},
    hysteresis_c: u8 = 3,
    poll_ms: u32 = 1000,

    pub fn name(self: *const SavedProfile) []const u8 {
        return self.name_buf[0..self.name_len];
    }

    pub fn setName(self: *SavedProfile, src: []const u8) void {
        const n = @min(src.len, self.name_buf.len);
        @memcpy(self.name_buf[0..n], src[0..n]);
        self.name_len = n;
    }

    pub fn toJson(self: *const SavedProfile) ProfileJson {
        return .{
            .name = self.name(),
            .mode = self.mode.asString(),
            .manual_cpu_pct = self.manual_cpu_pct,
            .manual_gpu_pct = self.manual_gpu_pct,
            .turbo_enabled = self.turbo_enabled,
            .hwp_dynamic_boost = self.hwp_dynamic_boost,
            .max_perf_pct = self.max_perf_pct,
            .pl1_w = self.pl1_w,
            .pl2_w = self.pl2_w,
            .uv_core_mv = self.uv_core_mv,
            .uv_cache_mv = self.uv_cache_mv,
            .uv_igpu_mv = self.uv_igpu_mv,
            .gpu_core_oc_mhz = self.gpu_core_oc_mhz,
            .gpu_mem_oc_mhz = self.gpu_mem_oc_mhz,
            .cpu_curve = if (self.has_curves) self.cpu_curve.slice() else &.{},
            .gpu_curve = if (self.has_curves) self.gpu_curve.slice() else &.{},
            .hysteresis_c = if (self.has_curves) self.hysteresis_c else null,
            .poll_ms = if (self.has_curves) self.poll_ms else null,
        };
    }
};

pub const RuntimeConfig = struct {
    mode: FanMode = .auto,
    manual_cpu_pct: u8 = 50,
    manual_gpu_pct: u8 = 50,
    hysteresis_c: u8 = 3,
    poll_ms: u32 = 1000,
    cpu_safety_temp_c: u8 = 95,
    gpu_safety_temp_c: u8 = 88,
    cpu_curve: fan_curve.FanCurve = fan_curve.defaultCpuCurve(),
    gpu_curve: fan_curve.FanCurve = fan_curve.defaultGpuCurve(),

    turbo_enabled: bool = true,
    hwp_dynamic_boost: bool = true,
    max_perf_pct: u8 = 100,
    pl1_w: u32 = 45,
    pl2_w: u32 = 56,
    uv_core_mv: i32 = 0,
    uv_cache_mv: i32 = 0,
    uv_igpu_mv: i32 = 0,
    gpu_core_oc_mhz: i32 = 0,
    gpu_mem_oc_mhz: i32 = 0,

    profiles: [max_profiles]SavedProfile = undefined,
    profiles_len: usize = 0,

    pub fn upsertProfile(self: *RuntimeConfig, prof: SavedProfile) !void {
        if (prof.name_len == 0) return error.InvalidProfileName;
        var i: usize = 0;
        while (i < self.profiles_len) : (i += 1) {
            if (std.mem.eql(u8, self.profiles[i].name(), prof.name())) {
                self.profiles[i] = prof;
                return;
            }
        }
        if (self.profiles_len >= max_profiles) return error.TooManyProfiles;
        self.profiles[self.profiles_len] = prof;
        self.profiles_len += 1;
    }

    pub fn findProfile(self: *const RuntimeConfig, target: []const u8) ?*const SavedProfile {
        var i: usize = 0;
        while (i < self.profiles_len) : (i += 1) {
            if (std.mem.eql(u8, self.profiles[i].name(), target)) {
                return &self.profiles[i];
            }
        }
        return null;
    }

    pub fn deleteProfile(self: *RuntimeConfig, target: []const u8) bool {
        var i: usize = 0;
        while (i < self.profiles_len) : (i += 1) {
            if (std.mem.eql(u8, self.profiles[i].name(), target)) {
                var j = i;
                while (j + 1 < self.profiles_len) : (j += 1) {
                    self.profiles[j] = self.profiles[j + 1];
                }
                self.profiles_len -= 1;
                return true;
            }
        }
        return false;
    }

    pub fn snapshotCurrentProfile(self: *const RuntimeConfig, name: []const u8) SavedProfile {
        var p = SavedProfile{
            .mode = self.mode,
            .manual_cpu_pct = self.manual_cpu_pct,
            .manual_gpu_pct = self.manual_gpu_pct,
            .turbo_enabled = self.turbo_enabled,
            .hwp_dynamic_boost = self.hwp_dynamic_boost,
            .max_perf_pct = self.max_perf_pct,
            .pl1_w = self.pl1_w,
            .pl2_w = self.pl2_w,
            .uv_core_mv = self.uv_core_mv,
            .uv_cache_mv = self.uv_cache_mv,
            .uv_igpu_mv = self.uv_igpu_mv,
            .gpu_core_oc_mhz = self.gpu_core_oc_mhz,
            .gpu_mem_oc_mhz = self.gpu_mem_oc_mhz,
            .has_curves = true,
            .cpu_curve = self.cpu_curve,
            .gpu_curve = self.gpu_curve,
            .hysteresis_c = self.hysteresis_c,
            .poll_ms = self.poll_ms,
        };
        p.setName(name);
        return p;
    }

    pub fn profilesJson(self: *const RuntimeConfig, buf: *[max_profiles]ProfileJson) []const ProfileJson {
        var i: usize = 0;
        while (i < self.profiles_len) : (i += 1) {
            buf[i] = self.profiles[i].toJson();
        }
        return buf[0..self.profiles_len];
    }
};

const ConfigFileJson = struct {
    mode: []const u8 = "auto",
    manual_cpu_pct: u8 = 50,
    manual_gpu_pct: u8 = 50,
    hysteresis_c: u8 = 3,
    poll_ms: u32 = 1000,
    cpu_safety_temp_c: u8 = 95,
    gpu_safety_temp_c: u8 = 88,
    cpu_curve: []const fan_curve.CurvePoint = &.{},
    gpu_curve: []const fan_curve.CurvePoint = &.{},

    turbo_enabled: bool = true,
    hwp_dynamic_boost: bool = true,
    max_perf_pct: u8 = 100,
    pl1_w: u32 = 45,
    pl2_w: u32 = 56,
    uv_core_mv: i32 = 0,
    uv_cache_mv: i32 = 0,
    uv_igpu_mv: i32 = 0,
    gpu_core_oc_mhz: i32 = 0,
    gpu_mem_oc_mhz: i32 = 0,
    profiles: []const ProfileJson = &.{},
};

pub fn load(allocator: std.mem.Allocator, path: []const u8) RuntimeConfig {
    var cfg = RuntimeConfig{};
    const file = std.fs.openFileAbsolute(path, .{}) catch return cfg;
    defer file.close();

    const data = file.readToEndAlloc(allocator, 128 * 1024) catch return cfg;
    defer allocator.free(data);

    const parsed = std.json.parseFromSlice(ConfigFileJson, allocator, data, .{
        .ignore_unknown_fields = true,
    }) catch return cfg;
    defer parsed.deinit();

    const v = parsed.value;
    if (FanMode.fromString(v.mode)) |mode| {
        cfg.mode = mode;
    }
    cfg.manual_cpu_pct = @min(v.manual_cpu_pct, 100);
    cfg.manual_gpu_pct = @min(v.manual_gpu_pct, 100);
    cfg.hysteresis_c = @min(v.hysteresis_c, 20);
    cfg.poll_ms = std.math.clamp(v.poll_ms, 250, 10_000);
    cfg.cpu_safety_temp_c = std.math.clamp(v.cpu_safety_temp_c, 70, 105);
    cfg.gpu_safety_temp_c = std.math.clamp(v.gpu_safety_temp_c, 65, 100);

    cfg.turbo_enabled = v.turbo_enabled;
    cfg.hwp_dynamic_boost = v.hwp_dynamic_boost;
    cfg.max_perf_pct = std.math.clamp(v.max_perf_pct, 20, 100);
    cfg.pl1_w = std.math.clamp(v.pl1_w, 15, 65);
    cfg.pl2_w = std.math.clamp(v.pl2_w, 20, 75);
    cfg.uv_core_mv = std.math.clamp(v.uv_core_mv, -160, 0);
    cfg.uv_cache_mv = std.math.clamp(v.uv_cache_mv, -160, 0);
    cfg.uv_igpu_mv = std.math.clamp(v.uv_igpu_mv, -160, 0);
    cfg.gpu_core_oc_mhz = std.math.clamp(v.gpu_core_oc_mhz, 0, 300);
    cfg.gpu_mem_oc_mhz = std.math.clamp(v.gpu_mem_oc_mhz, 0, 800);

    if (parseCurvePoints(v.cpu_curve)) |curve| {
        cfg.cpu_curve = curve;
    }
    if (parseCurvePoints(v.gpu_curve)) |curve| {
        cfg.gpu_curve = curve;
    }

    for (v.profiles) |pj| {
        if (pj.name.len == 0) continue;
        var p = SavedProfile{
            .mode = FanMode.fromString(pj.mode) orelse .auto,
            .manual_cpu_pct = @min(pj.manual_cpu_pct, 100),
            .manual_gpu_pct = @min(pj.manual_gpu_pct, 100),
            .turbo_enabled = pj.turbo_enabled,
            .hwp_dynamic_boost = pj.hwp_dynamic_boost,
            .max_perf_pct = std.math.clamp(pj.max_perf_pct, 20, 100),
            .pl1_w = std.math.clamp(pj.pl1_w, 15, 65),
            .pl2_w = std.math.clamp(pj.pl2_w, 20, 75),
            .uv_core_mv = std.math.clamp(pj.uv_core_mv, -160, 0),
            .uv_cache_mv = std.math.clamp(pj.uv_cache_mv, -160, 0),
            .uv_igpu_mv = std.math.clamp(pj.uv_igpu_mv, -160, 0),
            .gpu_core_oc_mhz = std.math.clamp(pj.gpu_core_oc_mhz, 0, 300),
            .gpu_mem_oc_mhz = std.math.clamp(pj.gpu_mem_oc_mhz, 0, 800),
            .hysteresis_c = @min(pj.hysteresis_c orelse 3, 20),
            .poll_ms = std.math.clamp(pj.poll_ms orelse 1000, 250, 10_000),
        };
        if (parseCurvePoints(pj.cpu_curve)) |cpu_c| {
            if (parseCurvePoints(pj.gpu_curve)) |gpu_c| {
                p.has_curves = true;
                p.cpu_curve = cpu_c;
                p.gpu_curve = gpu_c;
            }
        }
        p.setName(pj.name);
        cfg.upsertProfile(p) catch break;
    }
    return cfg;
}

pub fn save(allocator: std.mem.Allocator, path: []const u8, cfg: *const RuntimeConfig) !void {
    if (std.fs.path.dirname(path)) |dir| {
        std.fs.makeDirAbsolute(dir) catch |err| switch (err) {
            error.PathAlreadyExists => {},
            else => return err,
        };
    }

    var prof_buf: [max_profiles]ProfileJson = undefined;

    const payload = ConfigFileJson{
        .mode = cfg.mode.asString(),
        .manual_cpu_pct = cfg.manual_cpu_pct,
        .manual_gpu_pct = cfg.manual_gpu_pct,
        .hysteresis_c = cfg.hysteresis_c,
        .poll_ms = cfg.poll_ms,
        .cpu_safety_temp_c = cfg.cpu_safety_temp_c,
        .gpu_safety_temp_c = cfg.gpu_safety_temp_c,
        .cpu_curve = cfg.cpu_curve.slice(),
        .gpu_curve = cfg.gpu_curve.slice(),
        .turbo_enabled = cfg.turbo_enabled,
        .hwp_dynamic_boost = cfg.hwp_dynamic_boost,
        .max_perf_pct = cfg.max_perf_pct,
        .pl1_w = cfg.pl1_w,
        .pl2_w = cfg.pl2_w,
        .uv_core_mv = cfg.uv_core_mv,
        .uv_cache_mv = cfg.uv_cache_mv,
        .uv_igpu_mv = cfg.uv_igpu_mv,
        .gpu_core_oc_mhz = cfg.gpu_core_oc_mhz,
        .gpu_mem_oc_mhz = cfg.gpu_mem_oc_mhz,
        .profiles = cfg.profilesJson(&prof_buf),
    };

    var out = std.ArrayList(u8).init(allocator);
    defer out.deinit();
    try std.json.stringify(payload, .{ .whitespace = .indent_2 }, out.writer());
    try out.append('\n');

    const tmp_path = try std.fmt.allocPrint(allocator, "{s}.tmp", .{path});
    defer allocator.free(tmp_path);

    const file = try std.fs.createFileAbsolute(tmp_path, .{ .truncate = true, .mode = 0o644 });
    errdefer std.fs.deleteFileAbsolute(tmp_path) catch {};
    try file.writeAll(out.items);
    file.close();

    try std.fs.renameAbsolute(tmp_path, path);
}

fn parseCurvePoints(items: []const fan_curve.CurvePoint) ?fan_curve.FanCurve {
    if (items.len < 2 or items.len > fan_curve.max_points) return null;
    return fan_curve.FanCurve.fromSlice(items) catch null;
}

test "config save/load round-trip, corruption fallback, and profile management" {
    const alloc = std.testing.allocator;
    const path = "/tmp/thermect-unit-config.json";
    defer std.fs.deleteFileAbsolute(path) catch {};

    var cfg = RuntimeConfig{};
    cfg.mode = .curve;
    cfg.turbo_enabled = false;
    cfg.pl1_w = 38;
    cfg.pl2_w = 48;
    cfg.uv_core_mv = -85;
    cfg.gpu_core_oc_mhz = 110;
    cfg.gpu_mem_oc_mhz = 300;
    try cfg.upsertProfile(cfg.snapshotCurrentProfile("Gaming"));
    try cfg.upsertProfile(cfg.snapshotCurrentProfile("Quiet"));
    // Overwrite existing profile name.
    var updated = cfg.snapshotCurrentProfile("Gaming");
    updated.gpu_core_oc_mhz = 140;
    try cfg.upsertProfile(updated);
    try std.testing.expectEqual(@as(usize, 2), cfg.profiles_len);
    try std.testing.expectEqual(@as(i32, 140), cfg.findProfile("Gaming").?.gpu_core_oc_mhz);

    try save(alloc, path, &cfg);
    const loaded = load(alloc, path);
    try std.testing.expectEqual(FanMode.curve, loaded.mode);
    try std.testing.expect(!loaded.turbo_enabled);
    try std.testing.expectEqual(@as(u32, 38), loaded.pl1_w);
    try std.testing.expectEqual(@as(i32, -85), loaded.uv_core_mv);
    try std.testing.expectEqual(@as(usize, 2), loaded.profiles_len);
    try std.testing.expectEqual(@as(i32, 140), loaded.findProfile("Gaming").?.gpu_core_oc_mhz);

    // Delete missing returns false; delete existing shrinks list.
    try std.testing.expect(!cfg.deleteProfile("Missing"));
    try std.testing.expect(cfg.deleteProfile("Gaming"));
    try std.testing.expectEqual(@as(usize, 1), cfg.profiles_len);

    // Fill to max_profiles and confirm 17th fails.
    var i: usize = 0;
    while (cfg.profiles_len < max_profiles) : (i += 1) {
        var name_buf: [24]u8 = undefined;
        const pname = try std.fmt.bufPrint(&name_buf, "P{d}", .{i});
        try cfg.upsertProfile(cfg.snapshotCurrentProfile(pname));
    }
    try std.testing.expectError(error.TooManyProfiles, cfg.upsertProfile(cfg.snapshotCurrentProfile("Overflow")));

    // Corrupted JSON falls back cleanly to safe defaults.
    {
        const f = try std.fs.createFileAbsolute(path, .{ .truncate = true });
        try f.writeAll("{not valid json!!!");
        f.close();
    }
    const recovered = load(alloc, path);
    try std.testing.expectEqual(FanMode.auto, recovered.mode);
    try std.testing.expectEqual(@as(i32, 0), recovered.gpu_core_oc_mhz);
    try std.testing.expectEqual(@as(i32, 0), recovered.uv_core_mv);

    // Out-of-range persisted values get clamped safely on load.
    {
        const f = try std.fs.createFileAbsolute(path, .{ .truncate = true });
        try f.writeAll(
            \\{"mode":"turbo","manual_cpu_pct":250,"pl1_w":500,"uv_core_mv":50,"gpu_core_oc_mhz":999,"gpu_mem_oc_mhz":9999}
        );
        f.close();
    }
    const clamped = load(alloc, path);
    try std.testing.expectEqual(@as(u8, 100), clamped.manual_cpu_pct);
    try std.testing.expectEqual(@as(u32, 65), clamped.pl1_w);
    try std.testing.expectEqual(@as(i32, 0), clamped.uv_core_mv);
    try std.testing.expectEqual(@as(i32, 300), clamped.gpu_core_oc_mhz);
    try std.testing.expectEqual(@as(i32, 800), clamped.gpu_mem_oc_mhz);
}
