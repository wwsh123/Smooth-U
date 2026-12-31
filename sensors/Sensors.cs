using System.Buffers.Binary;
using System.ServiceProcess;
using LibreHardwareMonitor.Hardware;

namespace SmoothUSensors;

// Never infer a DIMM temperature from a memory controller, a threshold or an ACPI zone.
internal readonly record struct Reading(float? Cpu, float? Memory)
{
    internal Reading Include(HardwareType type, string name, int index, float? value, ref int rank)
    {
        if (value is not (>= 1 and <= 150)) return this;
        if (type == HardwareType.Memory && index == 0 && name.StartsWith("DIMM #", StringComparison.Ordinal))
            return this with { Memory = Math.Max(Memory ?? 0, value.Value) };
        if (type != HardwareType.Cpu) return this;
        int priority = name switch
        {
            "CPU Package" => 4,
            "Core (Tctl/Tdie)" or "Core (Tdie)" or "Core (Tctl)" => 3,
            "Core Average" => 2,
            "Core Max" => 1,
            _ => 0
        };
        if (priority == 0 || priority < rank) return this;
        var cpu = priority == rank ? Math.Max(Cpu ?? 0, value.Value) : value;
        rank = priority;
        return this with { Cpu = cpu };
    }

    // Version, UTC seconds, two unsigned centidegrees Celsius (zero is unavailable).
    internal byte[] Frame()
    {
        var b = new byte[16];
        "SUT1"u8.CopyTo(b);
        BinaryPrimitives.WriteInt64LittleEndian(b.AsSpan(4), DateTimeOffset.UtcNow.ToUnixTimeSeconds());
        BinaryPrimitives.WriteUInt16LittleEndian(b.AsSpan(12), (ushort)Math.Round((Cpu ?? 0) * 100));
        BinaryPrimitives.WriteUInt16LittleEndian(b.AsSpan(14), (ushort)Math.Round((Memory ?? 0) * 100));
        return b;
    }
}

internal sealed class Sensors : IDisposable
{
    private readonly Computer pc = new() { IsCpuEnabled = true, IsMemoryEnabled = true };

    internal void Open()
    {
        // PawnIO is shared with other applications. Never install, reconfigure or stop it.
        using var driver = new ServiceController("PawnIO");
        if (driver.Status == ServiceControllerStatus.Stopped && driver.StartType == ServiceStartMode.Manual)
            driver.Start();
        driver.WaitForStatus(ServiceControllerStatus.Running, TimeSpan.FromSeconds(5));
        pc.Open();
    }

    internal Reading Read()
    {
        Reading result = default;
        int rank = 0;
        foreach (var hardware in pc.Hardware.ToArray())
        {
            if (hardware.HardwareType is not (HardwareType.Cpu or HardwareType.Memory)) continue;
            try
            {
                hardware.Update();
                foreach (var s in hardware.Sensors)
                    if (s.SensorType == SensorType.Temperature)
                        result = result.Include(hardware.HardwareType, s.Name, s.Index, s.Value, ref rank);
            }
            catch (Exception) { /* A missing DIMM must not suppress the CPU reading. */ }
        }
        return result;
    }

    public void Dispose() => pc.Close();
}
