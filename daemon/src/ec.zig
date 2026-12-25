const std = @import("std");

/// Verified Acer Predator PH315-51 EC register offsets.
pub const Reg = struct {
    pub const cpu_rpm_lo: u64 = 0x13;
    pub const cpu_rpm_hi: u64 = 0x14;
    pub const gpu_rpm_lo: u64 = 0x15;
    pub const gpu_rpm_hi: u64 = 0x16;

    pub const gpu_mode: u64 = 0x21;
    pub const cpu_mode: u64 = 0x22;

    pub const cpu_target: u64 = 0x37;
    pub const gpu_target: u64 = 0x3a;
};

pub const ModeVal = struct {
    pub const gpu_manual: u8 = 0x30;
    pub const gpu_auto: u8 = 0x10;
    pub const cpu_manual: u8 = 0x0c;
    pub const cpu_auto: u8 = 0x04;
};

pub const max_rpm_scalar: u16 = 6122;

pub const FanReadings = struct {
    cpu_raw: u16,
    gpu_raw: u16,
    cpu_rpm: u16,
    gpu_rpm: u16,
};

pub const Ec = struct {
    fd: ?std.posix.fd_t = null,
    mock: bool = false,
    mock_mem: [256]u8 = [_]u8{0} ** 256,
    manual_active: bool = false,

    pub fn openReal(ec_path: []const u8) !Ec {
        const fd = try std.posix.open(
            ec_path,
            .{ .ACCMODE = .RDWR, .CLOEXEC = true },
            0,
        );
        return .{
            .fd = fd,
            .mock = false,
            .manual_active = false,
        };
    }

    pub fn initMock() Ec {
        var ec = Ec{
            .fd = null,
            .mock = true,
            .manual_active = false,
        };
        ec.mock_mem[Reg.gpu_mode] = ModeVal.gpu_auto;
        ec.mock_mem[Reg.cpu_mode] = ModeVal.cpu_auto;
        ec.updateMockRpms(35, 35);
        return ec;
    }

    pub fn close(self: *Ec) void {
        if (self.fd) |fd| {
            std.posix.close(fd);
            self.fd = null;
        }
    }

    pub fn readByte(self: *Ec, offset: u64) !u8 {
        if (self.mock) {
            if (offset >= self.mock_mem.len) return error.InvalidOffset;
            return self.mock_mem[@intCast(offset)];
        }
        const fd = self.fd orelse return error.EcClosed;
        var buf: [1]u8 = undefined;
        const n = try std.posix.pread(fd, &buf, offset);
        if (n != 1) return error.ShortRead;
        return buf[0];
    }

    pub fn writeByte(self: *Ec, offset: u64, value: u8) !void {
        if (self.mock) {
            if (offset >= self.mock_mem.len) return error.InvalidOffset;
            self.mock_mem[@intCast(offset)] = value;
            return;
        }
        const fd = self.fd orelse return error.EcClosed;
        const buf = [_]u8{value};
        const n = try std.posix.pwrite(fd, &buf, offset);
        if (n != 1) return error.ShortWrite;
    }

    pub fn readU16Le(self: *Ec, lo_offset: u64) !u16 {
        if (self.mock) {
            if (lo_offset + 1 >= self.mock_mem.len) return error.InvalidOffset;
            const lo = self.mock_mem[@intCast(lo_offset)];
            const hi = self.mock_mem[@intCast(lo_offset + 1)];
            return @as(u16, lo) | (@as(u16, hi) << 8);
        }
        const fd = self.fd orelse return error.EcClosed;
        var buf: [2]u8 = undefined;
        const n = try std.posix.pread(fd, &buf, lo_offset);
        if (n != 2) return error.ShortRead;
        return std.mem.readInt(u16, &buf, .little);
    }

    pub fn readFans(self: *Ec) !FanReadings {
        const cpu_raw = try self.readU16Le(Reg.cpu_rpm_lo);
        const gpu_raw = try self.readU16Le(Reg.gpu_rpm_lo);
        return .{
            .cpu_raw = cpu_raw,
            .gpu_raw = gpu_raw,
            // PH315-51 exposes raw u16 LE in 0..6122 scalar units.
            // Expose both raw and clamped RPM so hardware calibration is explicit.
            .cpu_rpm = @min(cpu_raw, max_rpm_scalar),
            .gpu_rpm = @min(gpu_raw, max_rpm_scalar),
        };
    }

    /// Sets both CPU and GPU fans to manual percentages (0..100).
    /// Target registers are written before enabling manual mode to avoid stale spikes.
    pub fn setManual(self: *Ec, cpu_pct: u8, gpu_pct: u8) !void {
        const cpu = @min(cpu_pct, 100);
        const gpu = @min(gpu_pct, 100);

        try self.writeByte(Reg.cpu_target, cpu);
        try self.writeByte(Reg.gpu_target, gpu);

        if (!self.manual_active) {
            try self.writeByte(Reg.cpu_mode, ModeVal.cpu_manual);
            errdefer self.writeByte(Reg.cpu_mode, ModeVal.cpu_auto) catch {};
            try self.writeByte(Reg.gpu_mode, ModeVal.gpu_manual);
            self.manual_active = true;
        }

        if (self.mock) {
            self.updateMockRpms(cpu, gpu);
        }
    }

    /// Restores BIOS Auto fan control (0x21 = 0x10, 0x22 = 0x04).
    /// Safe to call repeatedly during shutdown or error recovery.
    pub fn restoreBiosAuto(self: *Ec) !void {
        var first_err: ?anyerror = null;
        self.writeByte(Reg.gpu_mode, ModeVal.gpu_auto) catch |err| {
            first_err = err;
        };
        self.writeByte(Reg.cpu_mode, ModeVal.cpu_auto) catch |err| {
            if (first_err == null) first_err = err;
        };
        if (first_err) |err| return err;

        self.manual_active = false;
        if (self.mock) {
            self.updateMockRpms(35, 35);
        }
    }

    fn updateMockRpms(self: *Ec, cpu_pct: u8, gpu_pct: u8) void {
        const cpu_rpm: u16 = @intCast((@as(u32, cpu_pct) * max_rpm_scalar) / 100);
        const gpu_rpm: u16 = @intCast((@as(u32, gpu_pct) * max_rpm_scalar) / 100);
        self.mock_mem[Reg.cpu_rpm_lo] = @truncate(cpu_rpm);
        self.mock_mem[Reg.cpu_rpm_hi] = @truncate(cpu_rpm >> 8);
        self.mock_mem[Reg.gpu_rpm_lo] = @truncate(gpu_rpm);
        self.mock_mem[Reg.gpu_rpm_hi] = @truncate(gpu_rpm >> 8);
    }
};

test "mock EC manual and BIOS auto transitions" {
    var ec = Ec.initMock();
    defer ec.close();

    try std.testing.expectEqual(ModeVal.gpu_auto, try ec.readByte(Reg.gpu_mode));
    try std.testing.expectEqual(ModeVal.cpu_auto, try ec.readByte(Reg.cpu_mode));

    try ec.setManual(50, 100);
    try std.testing.expectEqual(ModeVal.gpu_manual, try ec.readByte(Reg.gpu_mode));
    try std.testing.expectEqual(ModeVal.cpu_manual, try ec.readByte(Reg.cpu_mode));
    try std.testing.expectEqual(@as(u8, 50), try ec.readByte(Reg.cpu_target));
    try std.testing.expectEqual(@as(u8, 100), try ec.readByte(Reg.gpu_target));

    const fans = try ec.readFans();
    try std.testing.expectEqual(@as(u16, 3061), fans.cpu_rpm);
    try std.testing.expectEqual(@as(u16, 6122), fans.gpu_rpm);

    // Out-of-range inputs are clamped to 100%.
    try ec.setManual(200, 150);
    try std.testing.expectEqual(@as(u8, 100), try ec.readByte(Reg.cpu_target));
    try std.testing.expectEqual(@as(u8, 100), try ec.readByte(Reg.gpu_target));

    try ec.restoreBiosAuto();
    try std.testing.expectEqual(ModeVal.gpu_auto, try ec.readByte(Reg.gpu_mode));
    try std.testing.expectEqual(ModeVal.cpu_auto, try ec.readByte(Reg.cpu_mode));
    try std.testing.expect(!ec.manual_active);
}

test "EC bounds checking, endianness, and idempotent restore" {
    var ec = Ec.initMock();
    defer ec.close();

    // Out-of-bounds offsets must fail cleanly.
    try std.testing.expectError(error.InvalidOffset, ec.readByte(256));
    try std.testing.expectError(error.InvalidOffset, ec.writeByte(256, 0x10));
    try std.testing.expectError(error.InvalidOffset, ec.readU16Le(255));

    // Verify little-endian u16 RPM decoding (0x1234 -> lo=0x34, hi=0x12).
    try ec.writeByte(Reg.cpu_rpm_lo, 0x34);
    try ec.writeByte(Reg.cpu_rpm_hi, 0x12);
    try ec.writeByte(Reg.gpu_rpm_lo, 0xFF);
    try ec.writeByte(Reg.gpu_rpm_hi, 0xFF);
    const fans = try ec.readFans();
    try std.testing.expectEqual(@as(u16, 0x1234), fans.cpu_raw);
    try std.testing.expectEqual(@as(u16, 0x1234), fans.cpu_rpm);
    // Clamped to max_rpm_scalar (6122) while preserving raw.
    try std.testing.expectEqual(@as(u16, 0xFFFF), fans.gpu_raw);
    try std.testing.expectEqual(max_rpm_scalar, fans.gpu_rpm);

    // Zero speed & idempotent BIOS auto restore.
    try ec.setManual(0, 0);
    try std.testing.expectEqual(@as(u8, 0), try ec.readByte(Reg.cpu_target));
    try std.testing.expectEqual(@as(u8, 0), try ec.readByte(Reg.gpu_target));
    try ec.restoreBiosAuto();
    try ec.restoreBiosAuto();
    try std.testing.expect(!ec.manual_active);
}
