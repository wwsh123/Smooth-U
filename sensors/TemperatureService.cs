using System.IO.Pipes;
using System.Security.AccessControl;
using System.Security.Principal;
using System.ServiceProcess;

namespace SmoothUSensors;

// Local, outbound only. The client cannot submit a command, a path or a sensor identifier.
internal sealed class TemperatureService : ServiceBase
{
    internal const string Id = "SmoothUSensors";
    internal const string Pipe = "SmoothU.Local.Temperatures.v1";
    private const int Slots = 4;
    private readonly CancellationTokenSource stop = new();
    private Task? worker;

    internal TemperatureService()
    {
        ServiceName = Id;
        AutoLog = false;
    }

    protected override void OnStart(string[] args)
    {
        var access = new PipeSecurity();
        access.AddAccessRule(new(new SecurityIdentifier(WellKnownSidType.NetworkSid, null), PipeAccessRights.FullControl, AccessControlType.Deny));
        access.AddAccessRule(new(new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null), PipeAccessRights.FullControl, AccessControlType.Allow));
        access.AddAccessRule(new(new SecurityIdentifier(WellKnownSidType.InteractiveSid, null), PipeAccessRights.Read | PipeAccessRights.Synchronize, AccessControlType.Allow));
        var streams = Enumerable.Range(0, Slots).Select(i =>
            NamedPipeServerStreamAcl.Create(Pipe, PipeDirection.Out, Slots, PipeTransmissionMode.Byte,
                PipeOptions.Asynchronous | (i == 0 ? PipeOptions.FirstPipeInstance : 0), 0, 4096, access)).ToArray();
        worker = Task.WhenAll(streams.Select(p => Task.Run(() => Serve(p, stop.Token))));
    }

    protected override void OnStop()
    {
        stop.Cancel();
        worker?.Wait(TimeSpan.FromSeconds(8));
    }

    private readonly object gate = new();
    private int clients;
    private Sensors? sensors;
    private byte[]? frame;
    private long sampledAt;

    private byte[] Sample()
    {
        lock (gate)
        {
            if (frame != null && Environment.TickCount64 - sampledAt < 1750) return frame;
            if (sensors == null)
            {
                var next = new Sensors();
                try { next.Open(); }
                catch { next.Dispose(); throw; }
                sensors = next;
            }
            frame = sensors.Read().Frame();
            sampledAt = Environment.TickCount64;
            return frame;
        }
    }

    private async Task Serve(NamedPipeServerStream pipe, CancellationToken token)
    {
        using (pipe)
        {
            while (!token.IsCancellationRequested)
            {
                try
                {
                    await pipe.WaitForConnectionAsync(token);
                    lock (gate) clients++;
                    try
                    {
                        while (!token.IsCancellationRequested)
                        {
                            var bytes = Sample();
                            using var send = CancellationTokenSource.CreateLinkedTokenSource(token);
                            send.CancelAfter(TimeSpan.FromSeconds(3));
                            await pipe.WriteAsync(bytes, send.Token);
                            await Task.Delay(TimeSpan.FromSeconds(2), token);
                        }
                    }
                    finally
                    {
                        lock (gate)
                        {
                            if (--clients == 0)
                            {
                                frame = null;
                                var old = sensors;
                                sensors = null;
                                old?.Dispose();
                            }
                        }
                    }
                }
                catch (Exception) when (!token.IsCancellationRequested)
                {
                    // A normal client disconnect also arrives as a broken pipe.
                }
                catch (Exception) when (token.IsCancellationRequested) { return; }
                finally
                {
                    try { pipe.Disconnect(); } catch (InvalidOperationException) { } catch (IOException) { }
                }
                if (!token.IsCancellationRequested) await Task.Delay(250);
            }
        }
    }
}
