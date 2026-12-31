using System.Diagnostics;
using System.Security.Principal;
using System.ServiceProcess;
using Microsoft.Win32;

namespace SmoothUSensors;

// Run explicitly as administrator. Only the single-file publish is supported.
// Never register a service pointing at a per-user or working directory.
internal static class Setup
{
    private const string Id = TemperatureService.Id;
    private static readonly string Folder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Smooth U Sensors");
    private static readonly string Exe = Path.Combine(Folder, Id + ".exe");
    private static readonly string Image = "\"" + Exe + "\"";
    private const string Key = @"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\" + Id;

    private static void RequireAdmin()
    {
        using var identity = WindowsIdentity.GetCurrent();
        if (!new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator))
            throw new InvalidOperationException("Run this setup command as administrator.");
    }

    private static void Configure(params string[] args)
    {
        var info = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "sc.exe")) { UseShellExecute = false };
        foreach (var arg in args) info.ArgumentList.Add(arg);
        using var tool = Process.Start(info) ?? throw new InvalidOperationException("Service manager unavailable.");
        tool.WaitForExit();
        if (tool.ExitCode != 0) throw new InvalidOperationException($"Service manager error {tool.ExitCode}.");
    }

    internal static void Install()
    {
        RequireAdmin();
        if (string.IsNullOrEmpty(Environment.ProcessPath) ||
            !string.Equals(Path.GetFileName(Environment.ProcessPath), Id + ".exe", StringComparison.OrdinalIgnoreCase) ||
            File.Exists(Path.Combine(AppContext.BaseDirectory, Id + ".dll")))
            throw new InvalidOperationException("Run the single-file publish of SmoothUSensors.exe.");
        if (Registry.GetValue(Key, "ImagePath", null) != null || Directory.Exists(Folder))
            throw new InvalidOperationException("Existing installation or folder. No files replaced.");
        Program.Check();
        bool created = false;
        Directory.CreateDirectory(Folder);
        try
        {
            File.Copy(Environment.ProcessPath!, Exe, overwrite: false);
            Configure("create", Id, "binPath=", Image, "start=", "auto", "DisplayName=", "Smooth U Sensors");
            created = true;
            Configure("description", Id, "Local CPU and DIMM temperatures, sampled only while a client is connected.");
            using (var service = new ServiceController(Id))
            {
                service.Start();
                service.WaitForStatus(ServiceControllerStatus.Running, TimeSpan.FromSeconds(15));
            }
            Program.Status().GetAwaiter().GetResult();
            Console.WriteLine("Smooth U Sensors is ready.");
        }
        catch
        {
            if (created) Unregister();
            DeleteFiles();
            throw;
        }
    }

    internal static void Remove()
    {
        RequireAdmin();
        Unregister();
        DeleteFiles();
    }

    private static void Unregister()
    {
        if (!string.Equals(Registry.GetValue(Key, "ImagePath", null) as string, Image, StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Service path mismatch. No service removed.");
        using var service = new ServiceController(Id);
        if (service.Status != ServiceControllerStatus.Stopped)
        {
            if (service.Status != ServiceControllerStatus.StopPending) service.Stop(stopDependentServices: false);
            service.WaitForStatus(ServiceControllerStatus.Stopped, TimeSpan.FromSeconds(15));
        }
        Configure("delete", Id);
    }

    private static void DeleteFiles()
    {
        for (int attempt = 0; ; attempt++)
        {
            try { File.Delete(Exe); break; }
            catch (Exception e) when (attempt < 20 && e is IOException or UnauthorizedAccessException) { Thread.Sleep(250); }
        }
        Directory.Delete(Folder, recursive: false);
    }
}
