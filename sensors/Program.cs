using System.Buffers.Binary;
using System.IO.Pipes;
using System.Security.Principal;
using System.ServiceProcess;
using LibreHardwareMonitor.Hardware;

namespace SmoothUSensors;

internal static class Program
{
    private static int Main(string[] args)
    {
        try
        {
            switch (args)
            {
                case [] when !Environment.UserInteractive:
                    ServiceBase.Run(new TemperatureService());
                    break;
                case ["--check"]:
                    Check();
                    break;
                case ["--status"]:
                    Status().GetAwaiter().GetResult();
                    break;
                case ["--install"]:
                    Setup.Install();
                    break;
                case ["--uninstall"]:
                    Setup.Remove();
                    break;
                case ["--self-test"]:
                    SelfTest();
                    break;
                default:
                    Console.WriteLine("SmoothUSensors --check | --status | --install | --uninstall | --self-test");
                    return 2;
            }
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.Message);
            return 1;
        }
    }

    internal static void Check()
    {
        using var sensors = new Sensors();
        sensors.Open();
        int valid = 0;
        for (int i = 0; i < 3; i++)
        {
            if (i > 0) Thread.Sleep(1500);
            var sample = sensors.Read();
            Console.WriteLine(sample);
            if (sample.Cpu != null) valid++;
        }
        if (valid < 2) throw new InvalidOperationException("No reliable CPU temperature. No service will be installed.");
    }

    internal static async Task Status()
    {
        using var cancel = new CancellationTokenSource(TimeSpan.FromSeconds(20));
        using var pipe = new NamedPipeClientStream(".", TemperatureService.Pipe, PipeDirection.In,
            PipeOptions.Asynchronous, TokenImpersonationLevel.Anonymous);
        await pipe.ConnectAsync(3000, cancel.Token);
        var b = new byte[16];
        int valid = 0;
        long last = 0;
        for (int i = 0; i < 3; i++)
        {
            await pipe.ReadExactlyAsync(b, cancel.Token);
            long time = BinaryPrimitives.ReadInt64LittleEndian(b.AsSpan(4));
            if (!b.AsSpan(0, 4).SequenceEqual("SUT1"u8) || time <= last ||
                DateTimeOffset.UtcNow.ToUnixTimeSeconds() - time is < 0 or > 10)
                throw new InvalidDataException("Invalid or stale sensor frame.");
            last = time;
            float cpu = BinaryPrimitives.ReadUInt16LittleEndian(b.AsSpan(12)) / 100f;
            float memory = BinaryPrimitives.ReadUInt16LittleEndian(b.AsSpan(14)) / 100f;
            Console.WriteLine(new Reading(cpu is >= 1 and <= 150 ? cpu : null, memory is >= 1 and <= 150 ? memory : null));
            if (cpu is >= 1 and <= 150) valid++;
        }
        if (valid < 2) throw new InvalidDataException("Service did not report reliable CPU data.");
    }

    private static void SelfTest()
    {
        int rank = 0;
        Reading r = default;
        r = r.Include(HardwareType.Cpu, "Core Max", 0, 69, ref rank)
            .Include(HardwareType.Cpu, "CPU Package", 1, 54, ref rank)
            .Include(HardwareType.Cpu, "Core Average", 2, 60, ref rank)
            .Include(HardwareType.Cpu, "CPU Package", 3, float.NaN, ref rank)
            .Include(HardwareType.Memory, "Thermal Sensor Critical Limit", 4, 110, ref rank)
            .Include(HardwareType.Memory, "DIMM #0", 0, 0, ref rank)
            .Include(HardwareType.Memory, "DIMM #1", 0, 200, ref rank);
        if (r != new Reading(54, null)) throw new InvalidDataException("Sensor selection");
        r = r.Include(HardwareType.Memory, "DIMM #2", 0, 44.5f, ref rank)
            .Include(HardwareType.Memory, "DIMM #3", 0, 43, ref rank);
        if (r.Memory != 44.5f || !r.Frame().AsSpan(12).SequenceEqual(new byte[] { 24, 21, 98, 17 }))
            throw new InvalidDataException("DIMM or frame encoding");
        Console.WriteLine("Sensor selection and frame encoding passed.");
    }
}
