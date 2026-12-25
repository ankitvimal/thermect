const std = @import("std");

pub const max_safe_core_mhz: i32 = 300;
pub const max_safe_mem_mhz: i32 = 800;

pub const NvmlStatus = struct {
    available: bool = false,
    temp_c: ?f32 = null,
    core_offset_mhz: i32 = 0,
    mem_offset_mhz: i32 = 0,
    core_min_mhz: i32 = 0,
    core_max_mhz: i32 = 0,
    mem_min_mhz: i32 = 0,
    mem_max_mhz: i32 = 0,
    graphics_clock_mhz: ?u32 = null,
    mem_clock_mhz: ?u32 = null,
};

const NvmlDevice = ?*anyopaque;
const NvmlReturn = c_int;
const nvml_success: NvmlReturn = 0;

const InitFn = *const fn () callconv(.C) NvmlReturn;
const ShutdownFn = *const fn () callconv(.C) NvmlReturn;
const GetHandleFn = *const fn (c_uint, *NvmlDevice) callconv(.C) NvmlReturn;
const GetTempFn = *const fn (NvmlDevice, c_int, *c_uint) callconv(.C) NvmlReturn;
const GetClockFn = *const fn (NvmlDevice, c_int, *c_uint) callconv(.C) NvmlReturn;
const GetVfMinMaxFn = *const fn (NvmlDevice, *c_int, *c_int) callconv(.C) NvmlReturn;
const GetVfOffsetFn = *const fn (NvmlDevice, *c_int) callconv(.C) NvmlReturn;
const SetVfOffsetFn = *const fn (NvmlDevice, c_int) callconv(.C) NvmlReturn;

pub const Nvml = struct {
    mock: bool = false,
    lib: ?std.DynLib = null,
    dev: NvmlDevice = null,

    shutdown_fn: ?ShutdownFn = null,
    get_temp_fn: ?GetTempFn = null,
    get_clock_fn: ?GetClockFn = null,
    get_gpc_minmax_fn: ?GetVfMinMaxFn = null,
    get_gpc_off_fn: ?GetVfOffsetFn = null,
    set_gpc_off_fn: ?SetVfOffsetFn = null,
    get_mem_minmax_fn: ?GetVfMinMaxFn = null,
    get_mem_off_fn: ?GetVfOffsetFn = null,
    set_mem_off_fn: ?SetVfOffsetFn = null,

    mock_core_off: i32 = 0,
    mock_mem_off: i32 = 0,
    core_min_mhz: i32 = 0,
    core_max_mhz: i32 = 0,
    mem_min_mhz: i32 = 0,
    mem_max_mhz: i32 = 0,
    oc_applied: bool = false,

    pub fn init(mock: bool) Nvml {
        if (mock) {
            return .{
                .mock = true,
                .core_min_mhz = 0,
                .core_max_mhz = max_safe_core_mhz,
                .mem_min_mhz = 0,
                .mem_max_mhz = max_safe_mem_mhz,
            };
        }

        var self = Nvml{};
        var lib = std.DynLib.open("libnvidia-ml.so.1") catch return self;

        const init_fn = lib.lookup(InitFn, "nvmlInit_v2") orelse {
            lib.close();
            return self;
        };
        const get_handle_fn = lib.lookup(GetHandleFn, "nvmlDeviceGetHandleByIndex_v2") orelse {
            lib.close();
            return self;
        };

        if (init_fn() != nvml_success) {
            lib.close();
            return self;
        }

        var dev: NvmlDevice = null;
        if (get_handle_fn(0, &dev) != nvml_success) {
            if (lib.lookup(ShutdownFn, "nvmlShutdown")) |shut| _ = shut();
            lib.close();
            return self;
        }

        self.lib = lib;
        self.dev = dev;
        self.shutdown_fn = self.lib.?.lookup(ShutdownFn, "nvmlShutdown");
        self.get_temp_fn = self.lib.?.lookup(GetTempFn, "nvmlDeviceGetTemperature");
        self.get_clock_fn = self.lib.?.lookup(GetClockFn, "nvmlDeviceGetClockInfo");
        self.get_gpc_minmax_fn = self.lib.?.lookup(GetVfMinMaxFn, "nvmlDeviceGetGpcClkMinMaxVfOffset");
        self.get_gpc_off_fn = self.lib.?.lookup(GetVfOffsetFn, "nvmlDeviceGetGpcClkVfOffset");
        self.set_gpc_off_fn = self.lib.?.lookup(SetVfOffsetFn, "nvmlDeviceSetGpcClkVfOffset");
        self.get_mem_minmax_fn = self.lib.?.lookup(GetVfMinMaxFn, "nvmlDeviceGetMemClkMinMaxVfOffset");
        self.get_mem_off_fn = self.lib.?.lookup(GetVfOffsetFn, "nvmlDeviceGetMemClkVfOffset");
        self.set_mem_off_fn = self.lib.?.lookup(SetVfOffsetFn, "nvmlDeviceSetMemClkVfOffset");

        if (self.get_gpc_minmax_fn) |f| {
            var lo: c_int = 0;
            var hi: c_int = 0;
            if (f(dev, &lo, &hi) == nvml_success) {
                self.core_min_mhz = @max(lo, 0);
                self.core_max_mhz = @min(hi, max_safe_core_mhz);
            }
        }
        if (self.get_mem_minmax_fn) |f| {
            var lo: c_int = 0;
            var hi: c_int = 0;
            if (f(dev, &lo, &hi) == nvml_success) {
                self.mem_min_mhz = @max(lo, 0);
                self.mem_max_mhz = @min(hi, max_safe_mem_mhz);
            }
        }

        return self;
    }

    pub fn deinit(self: *Nvml) void {
        if (self.oc_applied) {
            self.resetOffsets();
        }
        if (self.shutdown_fn) |shut| {
            _ = shut();
            self.shutdown_fn = null;
        }
        if (self.lib) |*lib| {
            lib.close();
            self.lib = null;
        }
        self.dev = null;
    }

    pub fn isAvailable(self: *const Nvml) bool {
        return self.mock or self.dev != null;
    }

    pub fn query(self: *const Nvml) NvmlStatus {
        if (self.mock) {
            return .{
                .available = true,
                .temp_c = 46.0,
                .core_offset_mhz = self.mock_core_off,
                .mem_offset_mhz = self.mock_mem_off,
                .core_min_mhz = self.core_min_mhz,
                .core_max_mhz = self.core_max_mhz,
                .mem_min_mhz = self.mem_min_mhz,
                .mem_max_mhz = self.mem_max_mhz,
                .graphics_clock_mhz = @intCast(@max(139, 139 + self.mock_core_off)),
                .mem_clock_mhz = @intCast(@max(405, 405 + self.mock_mem_off)),
            };
        }

        var st = NvmlStatus{
            .available = self.dev != null,
            .core_min_mhz = self.core_min_mhz,
            .core_max_mhz = self.core_max_mhz,
            .mem_min_mhz = self.mem_min_mhz,
            .mem_max_mhz = self.mem_max_mhz,
        };
        const dev = self.dev orelse return st;

        if (self.get_temp_fn) |f| {
            var temp: c_uint = 0;
            if (f(dev, 0, &temp) == nvml_success) {
                st.temp_c = @floatFromInt(temp);
            }
        }
        if (self.get_clock_fn) |f| {
            var clk: c_uint = 0;
            if (f(dev, 0, &clk) == nvml_success) {
                st.graphics_clock_mhz = clk;
            }
            if (f(dev, 2, &clk) == nvml_success) {
                st.mem_clock_mhz = clk;
            }
        }
        if (self.get_gpc_off_fn) |f| {
            var off: c_int = 0;
            if (f(dev, &off) == nvml_success) {
                st.core_offset_mhz = off;
            }
        }
        if (self.get_mem_off_fn) |f| {
            var off: c_int = 0;
            if (f(dev, &off) == nvml_success) {
                st.mem_offset_mhz = off;
            }
        }
        return st;
    }

    pub fn setOffsets(self: *Nvml, core_mhz: i32, mem_mhz: i32) !void {
        const core_clamped = std.math.clamp(core_mhz, self.core_min_mhz, self.core_max_mhz);
        const mem_clamped = std.math.clamp(mem_mhz, self.mem_min_mhz, self.mem_max_mhz);

        if (self.mock) {
            self.mock_core_off = core_clamped;
            self.mock_mem_off = mem_clamped;
            self.oc_applied = (core_clamped != 0 or mem_clamped != 0);
            return;
        }

        const dev = self.dev orelse return error.NvmlUnavailable;
        const set_gpc = self.set_gpc_off_fn orelse return error.NvmlOcUnsupported;
        const set_mem = self.set_mem_off_fn orelse return error.NvmlOcUnsupported;

        if (set_gpc(dev, core_clamped) != nvml_success) {
            return error.NvmlSetCoreFailed;
        }
        if (set_mem(dev, mem_clamped) != nvml_success) {
            // Roll back core offset on partial failure.
            _ = set_gpc(dev, 0);
            return error.NvmlSetMemFailed;
        }
        self.oc_applied = (core_clamped != 0 or mem_clamped != 0);
    }

    pub fn resetOffsets(self: *Nvml) void {
        if (self.mock) {
            self.mock_core_off = 0;
            self.mock_mem_off = 0;
            self.oc_applied = false;
            return;
        }
        const dev = self.dev orelse return;
        if (self.set_gpc_off_fn) |f| _ = f(dev, 0);
        if (self.set_mem_off_fn) |f| _ = f(dev, 0);
        self.oc_applied = false;
    }
};

test "mock NVML offset clamping and reset" {
    var nvml = Nvml.init(true);
    defer nvml.deinit();

    try std.testing.expect(nvml.isAvailable());
    try nvml.setOffsets(120, 350);
    const st1 = nvml.query();
    try std.testing.expectEqual(@as(i32, 120), st1.core_offset_mhz);
    try std.testing.expectEqual(@as(i32, 350), st1.mem_offset_mhz);

    // Hard safety cap rejects anything above +300 / +800 MHz.
    try nvml.setOffsets(9999, 9999);
    const st2 = nvml.query();
    try std.testing.expectEqual(max_safe_core_mhz, st2.core_offset_mhz);
    try std.testing.expectEqual(max_safe_mem_mhz, st2.mem_offset_mhz);

    nvml.resetOffsets();
    const st3 = nvml.query();
    try std.testing.expectEqual(@as(i32, 0), st3.core_offset_mhz);
    try std.testing.expectEqual(@as(i32, 0), st3.mem_offset_mhz);
}

test "mock NVML negative clamping, idempotent reset, and deinit cleanup" {
    var nvml = Nvml.init(true);
    try nvml.setOffsets(-50, -100);
    const st = nvml.query();
    try std.testing.expectEqual(@as(i32, 0), st.core_offset_mhz);
    try std.testing.expectEqual(@as(i32, 0), st.mem_offset_mhz);
    try std.testing.expect(!nvml.oc_applied);

    try nvml.setOffsets(150, 400);
    try std.testing.expect(nvml.oc_applied);
    nvml.deinit();
    try std.testing.expect(!nvml.oc_applied);
    try std.testing.expectEqual(@as(i32, 0), nvml.mock_core_off);
    try std.testing.expectEqual(@as(i32, 0), nvml.mock_mem_off);
}
