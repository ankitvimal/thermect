const std = @import("std");

pub const SensorSnapshot = struct {
    cpu_temp_c: ?f32 = null,
    gpu_temp_c: ?f32 = null,
};

pub const SensorReader = struct {
    allocator: std.mem.Allocator,
    mock: bool = false,
    coretemp_dir: ?[]u8 = null,
    cached_gpu_temp: ?f32 = null,
    last_gpu_poll_ms: i64 = 0,
    gpu_poll_interval_ms: i64 = 2000,

    pub fn init(allocator: std.mem.Allocator, mock: bool) SensorReader {
        var self = SensorReader{
            .allocator = allocator,
            .mock = mock,
        };
        if (!mock) {
            self.coretemp_dir = findHwmonByName(allocator, "coretemp") catch null;
        }
        return self;
    }

    pub fn deinit(self: *SensorReader) void {
        if (self.coretemp_dir) |path| {
            self.allocator.free(path);
            self.coretemp_dir = null;
        }
    }

    pub fn sample(self: *SensorReader, now_ms: i64, nvml_gpu_temp: ?f32) SensorSnapshot {
        if (self.mock) {
            return .{
                .cpu_temp_c = 54.0,
                .gpu_temp_c = nvml_gpu_temp orelse 46.0,
            };
        }

        const cpu = self.readCpuTemp();
        if (nvml_gpu_temp) |t| {
            self.cached_gpu_temp = t;
            self.last_gpu_poll_ms = now_ms;
        } else if (self.cached_gpu_temp == null or (now_ms - self.last_gpu_poll_ms) >= self.gpu_poll_interval_ms) {
            self.last_gpu_poll_ms = now_ms;
            self.cached_gpu_temp = readGpuTempNvidiaSmi(self.allocator);
        }

        return .{
            .cpu_temp_c = cpu,
            .gpu_temp_c = self.cached_gpu_temp,
        };
    }

    fn readCpuTemp(self: *SensorReader) ?f32 {
        if (self.coretemp_dir == null) {
            self.coretemp_dir = findHwmonByName(self.allocator, "coretemp") catch null;
        }
        const dir_path = self.coretemp_dir orelse return null;

        // Prefer the sensor labeled "Package id" (fallback to temp1_input or max core temp).
        var temp1_fallback: ?f32 = null;
        var best: ?f32 = null;
        var dir = std.fs.openDirAbsolute(dir_path, .{ .iterate = true }) catch return null;
        defer dir.close();

        var it = dir.iterate();
        while (it.next() catch null) |entry| {
            if (!std.mem.startsWith(u8, entry.name, "temp") or !std.mem.endsWith(u8, entry.name, "_input")) {
                continue;
            }
            var buf: [64]u8 = undefined;
            const raw = dir.readFile(entry.name, &buf) catch continue;
            const trimmed = std.mem.trim(u8, raw, " \t\r\n");
            const millic = std.fmt.parseFloat(f32, trimmed) catch continue;
            const deg = millic / 1000.0;
            if (deg < -20.0 or deg > 150.0) continue;

            const prefix = entry.name[0 .. entry.name.len - "_input".len];
            var label_name_buf: [64]u8 = undefined;
            if (std.fmt.bufPrint(&label_name_buf, "{s}_label", .{prefix})) |label_name| {
                var label_buf: [64]u8 = undefined;
                if (dir.readFile(label_name, &label_buf)) |label_raw| {
                    const label_trimmed = std.mem.trim(u8, label_raw, " \t\r\n");
                    if (std.mem.startsWith(u8, label_trimmed, "Package id")) {
                        return deg;
                    }
                } else |_| {}
            } else |_| {}

            if (std.mem.eql(u8, entry.name, "temp1_input")) {
                temp1_fallback = deg;
            }
            if (best == null or deg > best.?) {
                best = deg;
            }
        }
        return temp1_fallback orelse best;
    }
};

fn findHwmonByName(allocator: std.mem.Allocator, target_name: []const u8) !?[]u8 {
    var root = try std.fs.openDirAbsolute("/sys/class/hwmon", .{ .iterate = true });
    defer root.close();

    var it = root.iterate();
    while (try it.next()) |entry| {
        if (!std.mem.startsWith(u8, entry.name, "hwmon")) continue;
        const name_path = try std.fmt.allocPrint(allocator, "/sys/class/hwmon/{s}/name", .{entry.name});
        defer allocator.free(name_path);

        var file = std.fs.openFileAbsolute(name_path, .{}) catch continue;
        defer file.close();
        var buf: [64]u8 = undefined;
        const n = file.readAll(&buf) catch continue;
        const trimmed = std.mem.trim(u8, buf[0..n], " \t\r\n");
        if (std.mem.eql(u8, trimmed, target_name)) {
            return try std.fmt.allocPrint(allocator, "/sys/class/hwmon/{s}", .{entry.name});
        }
    }
    return null;
}

fn readGpuTempNvidiaSmi(allocator: std.mem.Allocator) ?f32 {
    const result = std.process.Child.run(.{
        .allocator = allocator,
        .argv = &.{
            "nvidia-smi",
            "--query-gpu=temperature.gpu",
            "--format=csv,noheader,nounits",
        },
        .max_output_bytes = 256,
    }) catch return null;
    defer allocator.free(result.stdout);
    defer allocator.free(result.stderr);

    switch (result.term) {
        .Exited => |code| if (code != 0) return null,
        else => return null,
    }

    const trimmed = std.mem.trim(u8, result.stdout, " \t\r\n");
    if (trimmed.len == 0) return null;
    const deg = std.fmt.parseFloat(f32, trimmed) catch return null;
    if (deg < -20.0 or deg > 150.0) return null;
    return deg;
}
