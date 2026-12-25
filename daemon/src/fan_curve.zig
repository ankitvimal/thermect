const std = @import("std");

pub const max_points: usize = 16;

pub const CurvePoint = struct {
    temp_c: u8,
    pct: u8,
};

pub const FanCurve = struct {
    points: [max_points]CurvePoint = undefined,
    len: usize = 0,

    pub fn fromSlice(src: []const CurvePoint) !FanCurve {
        if (src.len < 2 or src.len > max_points) return error.InvalidCurveLength;
        var curve = FanCurve{};
        var prev_temp: ?u8 = null;
        for (src, 0..) |pt, i| {
            if (pt.pct > 100) return error.InvalidPercentage;
            if (pt.temp_c > 120) return error.InvalidTemperature;
            if (prev_temp) |prev| {
                if (pt.temp_c <= prev) return error.NonAscendingTemperatures;
            }
            prev_temp = pt.temp_c;
            curve.points[i] = pt;
        }
        curve.len = src.len;
        return curve;
    }

    pub fn slice(self: *const FanCurve) []const CurvePoint {
        return self.points[0..self.len];
    }

    /// Piece-wise linear interpolation clamped to endpoint percentages.
    pub fn evaluate(self: *const FanCurve, temp_c: f32) u8 {
        if (self.len == 0) return 0;
        const first = self.points[0];
        if (temp_c <= @as(f32, @floatFromInt(first.temp_c))) {
            return first.pct;
        }
        const last = self.points[self.len - 1];
        if (temp_c >= @as(f32, @floatFromInt(last.temp_c))) {
            return last.pct;
        }

        var i: usize = 0;
        while (i + 1 < self.len) : (i += 1) {
            const p0 = self.points[i];
            const p1 = self.points[i + 1];
            const t0: f32 = @floatFromInt(p0.temp_c);
            const t1: f32 = @floatFromInt(p1.temp_c);
            if (temp_c >= t0 and temp_c <= t1) {
                const span = t1 - t0;
                if (span <= 0) return p1.pct;
                const frac = (temp_c - t0) / span;
                const v0: f32 = @floatFromInt(p0.pct);
                const v1: f32 = @floatFromInt(p1.pct);
                const interp = v0 + (v1 - v0) * frac;
                return @intFromFloat(std.math.clamp(@round(interp), 0.0, 100.0));
            }
        }
        return last.pct;
    }
};

/// Tracks falling-edge temperature hysteresis so fans do not oscillate rapidly.
pub const HysteresisTracker = struct {
    effective_temp: ?f32 = null,
    last_pct: u8 = 0,

    pub fn reset(self: *HysteresisTracker) void {
        self.effective_temp = null;
        self.last_pct = 0;
    }

    pub fn update(
        self: *HysteresisTracker,
        curve: *const FanCurve,
        temp_c: f32,
        hysteresis_c: f32,
        safety_temp_c: f32,
    ) u8 {
        if (temp_c >= safety_temp_c) {
            self.effective_temp = temp_c;
            self.last_pct = 100;
            return 100;
        }

        const prev_eff = self.effective_temp orelse {
            self.effective_temp = temp_c;
            const pct = curve.evaluate(temp_c);
            self.last_pct = pct;
            return pct;
        };

        if (temp_c >= prev_eff) {
            self.effective_temp = temp_c;
            const pct = curve.evaluate(temp_c);
            self.last_pct = pct;
            return pct;
        }

        // Cooling: only lower the effective temperature once it drops by hysteresis_c.
        if (prev_eff - temp_c >= @max(hysteresis_c, 0.0)) {
            self.effective_temp = temp_c;
            const pct = curve.evaluate(temp_c);
            self.last_pct = pct;
            return pct;
        }

        return self.last_pct;
    }
};

pub fn defaultCpuCurve() FanCurve {
    return FanCurve.fromSlice(&.{
        .{ .temp_c = 40, .pct = 25 },
        .{ .temp_c = 55, .pct = 40 },
        .{ .temp_c = 70, .pct = 65 },
        .{ .temp_c = 80, .pct = 85 },
        .{ .temp_c = 88, .pct = 100 },
    }) catch unreachable;
}

pub fn defaultGpuCurve() FanCurve {
    return FanCurve.fromSlice(&.{
        .{ .temp_c = 40, .pct = 25 },
        .{ .temp_c = 55, .pct = 45 },
        .{ .temp_c = 68, .pct = 70 },
        .{ .temp_c = 78, .pct = 90 },
        .{ .temp_c = 84, .pct = 100 },
    }) catch unreachable;
}

test "curve linear interpolation and clamping" {
    const curve = try FanCurve.fromSlice(&.{
        .{ .temp_c = 40, .pct = 20 },
        .{ .temp_c = 60, .pct = 60 },
        .{ .temp_c = 80, .pct = 100 },
    });

    try std.testing.expectEqual(@as(u8, 20), curve.evaluate(30));
    try std.testing.expectEqual(@as(u8, 20), curve.evaluate(40));
    try std.testing.expectEqual(@as(u8, 40), curve.evaluate(50));
    try std.testing.expectEqual(@as(u8, 60), curve.evaluate(60));
    try std.testing.expectEqual(@as(u8, 80), curve.evaluate(70));
    try std.testing.expectEqual(@as(u8, 100), curve.evaluate(80));
    try std.testing.expectEqual(@as(u8, 100), curve.evaluate(95));
}

test "curve validation rejects invalid ordering" {
    try std.testing.expectError(
        error.NonAscendingTemperatures,
        FanCurve.fromSlice(&.{
            .{ .temp_c = 50, .pct = 30 },
            .{ .temp_c = 50, .pct = 60 },
        }),
    );
    try std.testing.expectError(
        error.InvalidPercentage,
        FanCurve.fromSlice(&.{
            .{ .temp_c = 40, .pct = 30 },
            .{ .temp_c = 60, .pct = 105 },
        }),
    );
}

test "hysteresis holds speed on small drops and enforces safety override" {
    const curve = try FanCurve.fromSlice(&.{
        .{ .temp_c = 40, .pct = 20 },
        .{ .temp_c = 80, .pct = 100 },
    });

    var tracker = HysteresisTracker{};
    try std.testing.expectEqual(@as(u8, 60), tracker.update(&curve, 60, 3, 95));
    // Drop of 2°C (< 3°C hysteresis): keep previous fan %.
    try std.testing.expectEqual(@as(u8, 60), tracker.update(&curve, 58, 3, 95));
    // Drop of 4°C (>= 3°C hysteresis): lower fan %.
    try std.testing.expectEqual(@as(u8, 52), tracker.update(&curve, 56, 3, 95));
    // Safety override forces 100%.
    try std.testing.expectEqual(@as(u8, 100), tracker.update(&curve, 95, 3, 95));
}

test "curve boundary lengths, temp limits, and hysteresis reset" {
    try std.testing.expectError(error.InvalidCurveLength, FanCurve.fromSlice(&.{}));
    try std.testing.expectError(error.InvalidCurveLength, FanCurve.fromSlice(&.{.{ .temp_c = 40, .pct = 20 }}));

    var pts16: [max_points]CurvePoint = undefined;
    for (0..max_points) |i| {
        pts16[i] = .{
            .temp_c = @intCast(30 + i * 4),
            .pct = @intCast(@min(100, i * 7)),
        };
    }
    const c16 = try FanCurve.fromSlice(&pts16);
    try std.testing.expectEqual(@as(usize, 16), c16.len);

    var pts17: [max_points + 1]CurvePoint = undefined;
    try std.testing.expectError(error.InvalidCurveLength, FanCurve.fromSlice(&pts17));

    try std.testing.expectError(
        error.InvalidTemperature,
        FanCurve.fromSlice(&.{
            .{ .temp_c = 40, .pct = 20 },
            .{ .temp_c = 121, .pct = 100 },
        }),
    );

    const curve = try FanCurve.fromSlice(&.{
        .{ .temp_c = 40, .pct = 20 },
        .{ .temp_c = 80, .pct = 100 },
    });
    var tracker = HysteresisTracker{};
    try std.testing.expectEqual(@as(u8, 80), tracker.update(&curve, 70, 5, 95));
    // Rising temp responds immediately regardless of hysteresis.
    try std.testing.expectEqual(@as(u8, 90), tracker.update(&curve, 75, 5, 95));
    // Reset clears cached effective temp.
    tracker.reset();
    try std.testing.expect(tracker.effective_temp == null);
    try std.testing.expectEqual(@as(u8, 20), tracker.update(&curve, 40, 5, 95));
    // Zero hysteresis drops immediately.
    try std.testing.expectEqual(@as(u8, 100), tracker.update(&curve, 80, 0, 95));
    try std.testing.expectEqual(@as(u8, 98), tracker.update(&curve, 79, 0, 95));
}
