const std = @import("std");
const config = @import("config.zig");
const ec_mod = @import("ec.zig");
const fan_curve = @import("fan_curve.zig");
const nvml_mod = @import("nvml.zig");
const power_mod = @import("power.zig");
const protocol = @import("protocol.zig");
const sensors_mod = @import("sensors.zig");

const default_socket_path = "/run/thermect.sock";
const default_ec_path = "/sys/kernel/debug/ec/ec0/io";
const default_config_path = "/etc/thermect/config.json";
const default_group_name = "thermect";

var g_running = std.atomic.Value(bool).init(true);

fn handleSignal(_: c_int) callconv(.C) void {
    g_running.store(false, .release);
}

const CliOptions = struct {
    socket_path: []const u8 = default_socket_path,
    ec_path: []const u8 = default_ec_path,
    config_path: ?[]const u8 = default_config_path,
    group_name: ?[]const u8 = default_group_name,
    mock: bool = false,
    restore_auto: bool = false,
};

const DaemonState = struct {
    allocator: std.mem.Allocator,
    ec: *ec_mod.Ec,
    sensors: *sensors_mod.SensorReader,
    nvml: *nvml_mod.Nvml,
    power: *power_mod.PowerController,
    cfg: config.RuntimeConfig,
    config_path: ?[]const u8,
    cpu_tracker: fan_curve.HysteresisTracker = .{},
    gpu_tracker: fan_curve.HysteresisTracker = .{},
    target_cpu_pct: u8 = 0,
    target_gpu_pct: u8 = 0,
    safety_override_active: bool = false,
    consecutive_sensor_failures: u32 = 0,
    last_snapshot: sensors_mod.SensorSnapshot = .{},
    last_fans: ec_mod.FanReadings = .{ .cpu_raw = 0, .gpu_raw = 0, .cpu_rpm = 0, .gpu_rpm = 0 },
    last_power: power_mod.PowerStatus = .{},
    last_gpu_oc: nvml_mod.NvmlStatus = .{},
    last_control_ms: i64 = 0,

    fn sampleAll(self: *DaemonState, now_ms: i64) void {
        self.last_gpu_oc = self.nvml.query();
        self.last_snapshot = self.sensors.sample(now_ms, self.last_gpu_oc.temp_c);
        self.last_fans = self.ec.readFans() catch self.last_fans;
        self.last_power = self.power.sample(now_ms);
    }

    fn applyControlStep(self: *DaemonState, now_ms: i64, force: bool) void {
        if (!force and (now_ms - self.last_control_ms) < @as(i64, @intCast(self.cfg.poll_ms))) {
            return;
        }
        self.last_control_ms = now_ms;

        self.sampleAll(now_ms);
        self.safety_override_active = false;

        switch (self.cfg.mode) {
            .auto => {
                if (self.ec.manual_active or force) {
                    self.ec.restoreBiosAuto() catch |err| {
                        std.log.err("failed to restore BIOS auto: {s}", .{@errorName(err)});
                    };
                }
                self.target_cpu_pct = 0;
                self.target_gpu_pct = 0;
                self.cpu_tracker.reset();
                self.gpu_tracker.reset();
            },
            .turbo => {
                self.target_cpu_pct = 100;
                self.target_gpu_pct = 100;
                self.ec.setManual(100, 100) catch |err| {
                    std.log.err("failed to set turbo mode: {s}", .{@errorName(err)});
                };
            },
            .manual => {
                var cpu = self.cfg.manual_cpu_pct;
                var gpu = self.cfg.manual_gpu_pct;
                if (self.last_snapshot.cpu_temp_c) |t| {
                    if (t >= @as(f32, @floatFromInt(self.cfg.cpu_safety_temp_c))) {
                        cpu = 100;
                        gpu = 100;
                        self.safety_override_active = true;
                    }
                }
                if (self.last_snapshot.gpu_temp_c) |t| {
                    if (t >= @as(f32, @floatFromInt(self.cfg.gpu_safety_temp_c))) {
                        cpu = 100;
                        gpu = 100;
                        self.safety_override_active = true;
                    }
                }
                self.target_cpu_pct = cpu;
                self.target_gpu_pct = gpu;
                self.ec.setManual(cpu, gpu) catch |err| {
                    std.log.err("failed to set manual mode: {s}", .{@errorName(err)});
                };
            },
            .curve => {
                const cpu_temp = self.last_snapshot.cpu_temp_c;
                const gpu_temp = self.last_snapshot.gpu_temp_c;

                if (cpu_temp == null and gpu_temp == null) {
                    self.consecutive_sensor_failures += 1;
                    if (self.consecutive_sensor_failures >= 3) {
                        std.log.warn("repeated sensor failures in curve mode; reverting to BIOS auto", .{});
                        self.ec.restoreBiosAuto() catch {};
                    }
                    return;
                }

                self.consecutive_sensor_failures = 0;

                const hyst: f32 = @floatFromInt(self.cfg.hysteresis_c);
                const cpu_safe: f32 = @floatFromInt(self.cfg.cpu_safety_temp_c);
                const gpu_safe: f32 = @floatFromInt(self.cfg.gpu_safety_temp_c);

                var cpu_pct: u8 = if (cpu_temp) |t|
                    self.cpu_tracker.update(&self.cfg.cpu_curve, t, hyst, cpu_safe)
                else
                    60;

                var gpu_pct: u8 = if (gpu_temp) |t|
                    self.gpu_tracker.update(&self.cfg.gpu_curve, t, hyst, gpu_safe)
                else
                    cpu_pct;

                if ((cpu_temp != null and cpu_temp.? >= cpu_safe) or
                    (gpu_temp != null and gpu_temp.? >= gpu_safe))
                {
                    cpu_pct = 100;
                    gpu_pct = 100;
                    self.safety_override_active = true;
                }

                self.target_cpu_pct = cpu_pct;
                self.target_gpu_pct = gpu_pct;
                self.ec.setManual(cpu_pct, gpu_pct) catch |err| {
                    std.log.err("failed to apply curve target: {s}", .{@errorName(err)});
                };
            },
        }

        self.last_fans = self.ec.readFans() catch self.last_fans;
    }

    fn saveConfigIfConfigured(self: *DaemonState) void {
        const path = self.config_path orelse return;
        config.save(self.allocator, path, &self.cfg) catch |err| {
            std.log.warn("failed to persist config to {s}: {s}", .{ path, @errorName(err) });
        };
    }

    fn writeCurrentStatus(self: *DaemonState, writer: anytype, warnings: []const []const u8) !void {
        var prof_buf: [config.max_profiles]config.ProfileJson = undefined;
        try protocol.writeStatus(writer, .{
            .mode = self.cfg.mode,
            .manual_cpu_pct = self.cfg.manual_cpu_pct,
            .manual_gpu_pct = self.cfg.manual_gpu_pct,
            .target_cpu_pct = self.target_cpu_pct,
            .target_gpu_pct = self.target_gpu_pct,
            .cpu_raw = self.last_fans.cpu_raw,
            .gpu_raw = self.last_fans.gpu_raw,
            .cpu_rpm = self.last_fans.cpu_rpm,
            .gpu_rpm = self.last_fans.gpu_rpm,
            .cpu_temp_c = self.last_snapshot.cpu_temp_c,
            .gpu_temp_c = self.last_snapshot.gpu_temp_c,
            .hysteresis_c = self.cfg.hysteresis_c,
            .poll_ms = self.cfg.poll_ms,
            .cpu_safety_temp_c = self.cfg.cpu_safety_temp_c,
            .gpu_safety_temp_c = self.cfg.gpu_safety_temp_c,
            .safety_override_active = self.safety_override_active,
            .mock = self.ec.mock,
            .cpu_curve = self.cfg.cpu_curve.slice(),
            .gpu_curve = self.cfg.gpu_curve.slice(),
            .power = self.last_power,
            .gpu_oc = self.last_gpu_oc,
            .profiles = self.cfg.profilesJson(&prof_buf),
            .warnings = warnings,
        });
    }

    fn readRequestLine(stream: std.net.Stream, buf: []u8, timeout_ms: i64) ?usize {
        const deadline_ms = std.time.milliTimestamp() + timeout_ms;
        var total: usize = 0;
        while (total < buf.len) {
            const remaining = deadline_ms - std.time.milliTimestamp();
            if (remaining <= 0) return null;

            var pfd = [_]std.posix.pollfd{.{
                .fd = stream.handle,
                .events = std.posix.POLL.IN,
                .revents = 0,
            }};
            const poll_ms: i32 = @intCast(@min(remaining, std.math.maxInt(i32)));
            const ready = std.posix.poll(&pfd, poll_ms) catch return null;
            if (ready == 0) return null;

            const dn = std.posix.recv(stream.handle, buf[total..], std.posix.MSG.DONTWAIT) catch |err| switch (err) {
                error.WouldBlock => continue,
                else => return null,
            };
            if (dn == 0) break;
            total += dn;
            if (std.mem.indexOfScalar(u8, buf[0..total], '\n') != null) break;
        }
        return if (total == 0) null else total;
    }

    fn handleClient(self: *DaemonState, stream: std.net.Stream) void {
        defer stream.close();

        var read_buf: [protocol.max_request_bytes + 64]u8 = undefined;
        var out_buf = std.ArrayList(u8).init(self.allocator);
        defer out_buf.deinit();

        const n = readRequestLine(stream, &read_buf, 500) orelse return;

        // If the client sent more than max_request_bytes without closing, return a clean
        // error response and drain excess bytes so Linux does not emit ECONNRESET.
        if (n == read_buf.len and std.mem.indexOfScalar(u8, read_buf[0..n], '\n') == null) {
            protocol.writeError(out_buf.writer(), "RequestTooLarge") catch return;
            _ = stream.writeAll(out_buf.items) catch {};
            std.posix.shutdown(stream.handle, .send) catch {};
            var drain: [4096]u8 = undefined;
            var drained: usize = 0;
            while (drained < 65536) {
                const dn = std.posix.recv(stream.handle, &drain, std.posix.MSG.DONTWAIT) catch break;
                if (dn == 0) break;
                drained += dn;
            }
            return;
        }

        const slice = read_buf[0..n];
        const line = if (std.mem.indexOfScalar(u8, slice, '\n')) |idx|
            slice[0..idx]
        else
            slice;

        const cmd = protocol.parseRequest(self.allocator, line) catch |err| {
            out_buf.clearRetainingCapacity();
            protocol.writeError(out_buf.writer(), @errorName(err)) catch return;
            _ = stream.writeAll(out_buf.items) catch {};
            return;
        };

        const now_ms = std.time.milliTimestamp();
        switch (cmd) {
            .ping => {
                protocol.writePong(out_buf.writer()) catch return;
            },
            .status => {
                self.sampleAll(now_ms);
                self.writeCurrentStatus(out_buf.writer(), &.{}) catch return;
            },
            .reset_all => {
                self.cfg.mode = .auto;
                self.cfg.gpu_core_oc_mhz = 0;
                self.cfg.gpu_mem_oc_mhz = 0;
                self.cfg.uv_core_mv = 0;
                self.cfg.uv_cache_mv = 0;
                self.cfg.uv_igpu_mv = 0;
                self.nvml.resetOffsets();
                self.power.resetUndervolt();
                var warn_buf: [1][]const u8 = undefined;
                var warn_len: usize = 0;
                if (self.power.setTurbo(true, true, 100)) |_| {
                    self.cfg.turbo_enabled = true;
                    self.cfg.hwp_dynamic_boost = true;
                    self.cfg.max_perf_pct = 100;
                } else |_| {
                    warn_buf[warn_len] = "turbo_reset_failed";
                    warn_len += 1;
                }
                self.applyControlStep(now_ms, true);
                self.saveConfigIfConfigured();
                self.writeCurrentStatus(out_buf.writer(), warn_buf[0..warn_len]) catch return;
            },
            .set_mode => |mode| {
                self.cfg.mode = mode;
                self.applyControlStep(now_ms, true);
                self.saveConfigIfConfigured();
                self.writeCurrentStatus(out_buf.writer(), &.{}) catch return;
            },
            .set_manual => |m| {
                self.cfg.mode = .manual;
                self.cfg.manual_cpu_pct = m.cpu_pct;
                self.cfg.manual_gpu_pct = m.gpu_pct;
                self.applyControlStep(now_ms, true);
                self.saveConfigIfConfigured();
                self.writeCurrentStatus(out_buf.writer(), &.{}) catch return;
            },
            .set_curve => |c| {
                self.cfg.cpu_curve = c.cpu_curve;
                self.cfg.gpu_curve = c.gpu_curve;
                self.cfg.hysteresis_c = c.hysteresis_c;
                self.cfg.poll_ms = c.poll_ms;
                self.cpu_tracker.reset();
                self.gpu_tracker.reset();
                self.cfg.mode = .curve;
                self.applyControlStep(now_ms, true);
                self.saveConfigIfConfigured();
                self.writeCurrentStatus(out_buf.writer(), &.{}) catch return;
            },
            .set_turbo => |t| {
                self.power.setTurbo(t.enabled, t.hwp_dynamic_boost, t.max_perf_pct) catch |err| {
                    protocol.writeError(out_buf.writer(), @errorName(err)) catch return;
                    _ = stream.writeAll(out_buf.items) catch {};
                    return;
                };
                self.cfg.turbo_enabled = t.enabled;
                self.cfg.hwp_dynamic_boost = t.hwp_dynamic_boost;
                self.cfg.max_perf_pct = t.max_perf_pct;
                self.sampleAll(now_ms);
                self.saveConfigIfConfigured();
                self.writeCurrentStatus(out_buf.writer(), &.{}) catch return;
            },
            .set_gpu_oc => |oc| {
                self.nvml.setOffsets(oc.core_mhz, oc.mem_mhz) catch |err| {
                    protocol.writeError(out_buf.writer(), @errorName(err)) catch return;
                    _ = stream.writeAll(out_buf.items) catch {};
                    return;
                };
                self.cfg.gpu_core_oc_mhz = oc.core_mhz;
                self.cfg.gpu_mem_oc_mhz = oc.mem_mhz;
                self.sampleAll(now_ms);
                self.saveConfigIfConfigured();
                self.writeCurrentStatus(out_buf.writer(), &.{}) catch return;
            },
            .set_rapl => |r| {
                self.power.setRaplLimits(r.pl1_w, r.pl2_w) catch |err| {
                    protocol.writeError(out_buf.writer(), @errorName(err)) catch return;
                    _ = stream.writeAll(out_buf.items) catch {};
                    return;
                };
                self.cfg.pl1_w = r.pl1_w;
                self.cfg.pl2_w = r.pl2_w;
                self.sampleAll(now_ms);
                self.saveConfigIfConfigured();
                self.writeCurrentStatus(out_buf.writer(), &.{}) catch return;
            },
            .set_undervolt => |uv| {
                self.power.setUndervolt(uv.core_mv, uv.cache_mv, uv.igpu_mv) catch |err| {
                    protocol.writeError(out_buf.writer(), @errorName(err)) catch return;
                    _ = stream.writeAll(out_buf.items) catch {};
                    return;
                };
                self.cfg.uv_core_mv = uv.core_mv;
                self.cfg.uv_cache_mv = uv.cache_mv;
                self.cfg.uv_igpu_mv = uv.igpu_mv;
                self.sampleAll(now_ms);
                self.saveConfigIfConfigured();
                self.writeCurrentStatus(out_buf.writer(), &.{}) catch return;
            },
            .save_profile => |prof| {
                self.cfg.upsertProfile(prof) catch |err| {
                    protocol.writeError(out_buf.writer(), @errorName(err)) catch return;
                    _ = stream.writeAll(out_buf.items) catch {};
                    return;
                };
                self.saveConfigIfConfigured();
                self.sampleAll(now_ms);
                self.writeCurrentStatus(out_buf.writer(), &.{}) catch return;
            },
            .apply_profile => |name_arg| {
                const prof = (self.cfg.findProfile(name_arg.slice()) orelse {
                    protocol.writeError(out_buf.writer(), "ProfileNotFound") catch return;
                    _ = stream.writeAll(out_buf.items) catch {};
                    return;
                }).*;
                self.cfg.mode = prof.mode;
                self.cfg.manual_cpu_pct = prof.manual_cpu_pct;
                self.cfg.manual_gpu_pct = prof.manual_gpu_pct;
                if (prof.has_curves) {
                    self.cfg.cpu_curve = prof.cpu_curve;
                    self.cfg.gpu_curve = prof.gpu_curve;
                    self.cfg.hysteresis_c = prof.hysteresis_c;
                    self.cfg.poll_ms = prof.poll_ms;
                    self.cpu_tracker.reset();
                    self.gpu_tracker.reset();
                }

                var warn_buf: [4][]const u8 = undefined;
                var warn_len: usize = 0;

                if (self.power.setTurbo(prof.turbo_enabled, prof.hwp_dynamic_boost, prof.max_perf_pct)) |_| {
                    self.cfg.turbo_enabled = prof.turbo_enabled;
                    self.cfg.hwp_dynamic_boost = prof.hwp_dynamic_boost;
                    self.cfg.max_perf_pct = prof.max_perf_pct;
                } else |_| {
                    warn_buf[warn_len] = "turbo_apply_failed";
                    warn_len += 1;
                }

                if (self.power.setRaplLimits(prof.pl1_w, prof.pl2_w)) |_| {
                    self.cfg.pl1_w = prof.pl1_w;
                    self.cfg.pl2_w = prof.pl2_w;
                } else |_| {
                    warn_buf[warn_len] = "rapl_apply_failed";
                    warn_len += 1;
                }

                const wants_uv = prof.uv_core_mv != 0 or prof.uv_cache_mv != 0 or prof.uv_igpu_mv != 0;
                if (self.power.undervolt_locked) {
                    if (wants_uv) {
                        warn_buf[warn_len] = "undervolt_locked";
                        warn_len += 1;
                    }
                } else if (self.power.setUndervolt(prof.uv_core_mv, prof.uv_cache_mv, prof.uv_igpu_mv)) |_| {
                    self.cfg.uv_core_mv = prof.uv_core_mv;
                    self.cfg.uv_cache_mv = prof.uv_cache_mv;
                    self.cfg.uv_igpu_mv = prof.uv_igpu_mv;
                } else |_| {
                    warn_buf[warn_len] = "undervolt_apply_failed";
                    warn_len += 1;
                }

                const wants_oc = prof.gpu_core_oc_mhz != 0 or prof.gpu_mem_oc_mhz != 0;
                if (!self.nvml.isAvailable()) {
                    if (wants_oc) {
                        warn_buf[warn_len] = "gpu_oc_unavailable";
                        warn_len += 1;
                    }
                } else if (self.nvml.setOffsets(prof.gpu_core_oc_mhz, prof.gpu_mem_oc_mhz)) |_| {
                    self.cfg.gpu_core_oc_mhz = prof.gpu_core_oc_mhz;
                    self.cfg.gpu_mem_oc_mhz = prof.gpu_mem_oc_mhz;
                } else |_| {
                    warn_buf[warn_len] = "gpu_oc_apply_failed";
                    warn_len += 1;
                }

                self.applyControlStep(now_ms, true);
                self.saveConfigIfConfigured();
                self.writeCurrentStatus(out_buf.writer(), warn_buf[0..warn_len]) catch return;
            },
            .delete_profile => |name_arg| {
                _ = self.cfg.deleteProfile(name_arg.slice());
                self.saveConfigIfConfigured();
                self.sampleAll(now_ms);
                self.writeCurrentStatus(out_buf.writer(), &.{}) catch return;
            },
        }

        _ = stream.writeAll(out_buf.items) catch {};
    }
};

pub fn main() !void {
    var gpa = std.heap.GeneralPurposeAllocator(.{}){};
    defer _ = gpa.deinit();
    const allocator = gpa.allocator();

    const opts = try parseArgs(allocator);

    if (opts.restore_auto) {
        var ec = if (opts.mock) ec_mod.Ec.initMock() else try ec_mod.Ec.openReal(opts.ec_path);
        defer ec.close();
        try ec.restoreBiosAuto();

        var nvml = nvml_mod.Nvml.init(opts.mock);
        nvml.resetOffsets();
        nvml.deinit();

        var pwr = power_mod.PowerController.init(opts.mock);
        pwr.resetUndervolt();
        pwr.deinit();

        std.log.info("BIOS auto fan mode restored (0x21=0x10, 0x22=0x04); GPU OC & undervolt reset", .{});
        return;
    }

    installSignalHandlers();

    var ec = if (opts.mock) ec_mod.Ec.initMock() else try ec_mod.Ec.openReal(opts.ec_path);
    defer {
        std.log.info("restoring BIOS auto fan mode before exit", .{});
        ec.restoreBiosAuto() catch |err| {
            std.log.err("FAILED to restore BIOS auto on exit: {s}", .{@errorName(err)});
        };
        ec.close();
    }

    var nvml = nvml_mod.Nvml.init(opts.mock);
    defer nvml.deinit();

    var power = power_mod.PowerController.init(opts.mock);
    defer power.deinit();

    var sensors = sensors_mod.SensorReader.init(allocator, opts.mock);
    defer sensors.deinit();

    const loaded_cfg = if (opts.config_path) |path|
        config.load(allocator, path)
    else
        config.RuntimeConfig{};

    // Apply persisted Turbo Boost & RAPL limits on startup.
    // Undervolt & GPU OC stay at 0 on fresh daemon start to prevent boot-loops;
    // users apply them explicitly or via Saved Profiles.
    power.setTurbo(loaded_cfg.turbo_enabled, loaded_cfg.hwp_dynamic_boost, loaded_cfg.max_perf_pct) catch {};
    power.setRaplLimits(loaded_cfg.pl1_w, loaded_cfg.pl2_w) catch {};

    var state = DaemonState{
        .allocator = allocator,
        .ec = &ec,
        .sensors = &sensors,
        .nvml = &nvml,
        .power = &power,
        .cfg = loaded_cfg,
        .config_path = opts.config_path,
    };

    if (std.fs.path.dirname(opts.socket_path)) |dir| {
        std.fs.makeDirAbsolute(dir) catch |err| switch (err) {
            error.PathAlreadyExists => {},
            else => {},
        };
    }
    std.fs.deleteFileAbsolute(opts.socket_path) catch {};

    const addr = try std.net.Address.initUnix(opts.socket_path);
    var server = try addr.listen(.{ .reuse_address = true });
    defer {
        server.deinit();
        std.fs.deleteFileAbsolute(opts.socket_path) catch {};
    }

    configureSocketPermissions(opts.socket_path, opts.group_name);

    state.applyControlStep(std.time.milliTimestamp(), true);
    std.log.info("thermectd {s} listening on {s} (mock={}, nvml={}, uv_locked={})", .{
        protocol.version,
        opts.socket_path,
        opts.mock,
        nvml.isAvailable(),
        power.undervolt_locked,
    });

    while (g_running.load(.acquire)) {
        var pfd = [_]std.posix.pollfd{.{
            .fd = server.stream.handle,
            .events = std.posix.POLL.IN,
            .revents = 0,
        }};

        const ready = std.posix.poll(&pfd, 250) catch 0;
        if (!g_running.load(.acquire)) break;

        if (ready > 0 and (pfd[0].revents & std.posix.POLL.IN) != 0) {
            if (server.accept()) |conn| {
                state.handleClient(conn.stream);
            } else |_| {}
        }

        state.applyControlStep(std.time.milliTimestamp(), false);
    }
}

fn installSignalHandlers() void {
    const stop_act = std.posix.Sigaction{
        .handler = .{ .handler = handleSignal },
        .mask = std.posix.empty_sigset,
        .flags = 0,
    };
    std.posix.sigaction(std.posix.SIG.INT, &stop_act, null);
    std.posix.sigaction(std.posix.SIG.TERM, &stop_act, null);

    const ign_act = std.posix.Sigaction{
        .handler = .{ .handler = std.posix.SIG.IGN },
        .mask = std.posix.empty_sigset,
        .flags = 0,
    };
    std.posix.sigaction(std.posix.SIG.PIPE, &ign_act, null);
}

fn configureSocketPermissions(socket_path: []const u8, group_name: ?[]const u8) void {
    if (group_name) |gname| {
        if (lookupGroupGid(gname)) |gid| {
            const socket_z = std.posix.toPosixPath(socket_path) catch return;
            const rc = std.os.linux.syscall5(
                .fchownat,
                @as(usize, @bitCast(@as(isize, std.os.linux.AT.FDCWD))),
                @intFromPtr(&socket_z),
                std.math.maxInt(u32),
                gid,
                0,
            );
            const errno = std.posix.errno(rc);
            if (errno != .SUCCESS) {
                std.log.warn("could not chgrp {s} to {s}: {s}", .{ socket_path, gname, @tagName(errno) });
            }
        } else {
            std.log.warn("group '{s}' not found in /etc/group; socket {s} retains default owner", .{ gname, socket_path });
        }
    }
    std.posix.fchmodat(std.posix.AT.FDCWD, socket_path, 0o660, 0) catch |err| {
        std.log.warn("could not chmod 0660 {s}: {s}", .{ socket_path, @errorName(err) });
    };
}

fn lookupGroupGid(target_group: []const u8) ?std.posix.gid_t {
    const file = std.fs.openFileAbsolute("/etc/group", .{}) catch return null;
    defer file.close();

    var buf: [16 * 1024]u8 = undefined;
    const n = file.readAll(&buf) catch return null;
    var lines = std.mem.splitScalar(u8, buf[0..n], '\n');
    while (lines.next()) |line| {
        if (line.len == 0 or line[0] == '#') continue;
        var fields = std.mem.splitScalar(u8, line, ':');
        const name = fields.next() orelse continue;
        _ = fields.next() orelse continue;
        const gid_str = fields.next() orelse continue;
        if (std.mem.eql(u8, name, target_group)) {
            return std.fmt.parseInt(std.posix.gid_t, gid_str, 10) catch null;
        }
    }
    return null;
}

fn parseArgs(allocator: std.mem.Allocator) !CliOptions {
    var opts = CliOptions{};
    var args = try std.process.argsWithAllocator(allocator);
    defer args.deinit();
    _ = args.next();

    while (args.next()) |arg| {
        if (std.mem.eql(u8, arg, "--mock")) {
            opts.mock = true;
        } else if (std.mem.eql(u8, arg, "--restore-auto")) {
            opts.restore_auto = true;
        } else if (std.mem.eql(u8, arg, "--no-config")) {
            opts.config_path = null;
        } else if (std.mem.eql(u8, arg, "--socket")) {
            opts.socket_path = args.next() orelse return error.MissingArgumentValue;
        } else if (std.mem.eql(u8, arg, "--ec-path")) {
            opts.ec_path = args.next() orelse return error.MissingArgumentValue;
        } else if (std.mem.eql(u8, arg, "--config")) {
            opts.config_path = args.next() orelse return error.MissingArgumentValue;
        } else if (std.mem.eql(u8, arg, "--group")) {
            opts.group_name = args.next() orelse return error.MissingArgumentValue;
        } else if (std.mem.eql(u8, arg, "--help") or std.mem.eql(u8, arg, "-h")) {
            const stdout = std.io.getStdOut().writer();
            try stdout.writeAll(
                \\thermectd - Acer Predator PH315-51 fan, OC, & power daemon
                \\
                \\Options:
                \\  --socket <path>   Unix socket path (default: /run/thermect.sock)
                \\  --ec-path <path>  EC debugfs path (default: /sys/kernel/debug/ec/ec0/io)
                \\  --config <path>   JSON config path (default: /etc/thermect/config.json)
                \\  --no-config       Disable config persistence
                \\  --group <name>    Socket group owner (default: thermect)
                \\  --mock            Use in-memory mock EC, NVML, MSR & sensors
                \\  --restore-auto    Restore BIOS Auto, reset GPU OC & undervolt, and exit
                \\
            );
            std.process.exit(0);
        } else {
            return error.UnknownArgument;
        }
    }
    return opts;
}

test {
    _ = config;
    _ = ec_mod;
    _ = fan_curve;
    _ = nvml_mod;
    _ = power_mod;
    _ = protocol;
}
