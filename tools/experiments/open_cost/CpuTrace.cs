// Only the private Excel process. Record elapsed and total CPU milliseconds, no stack or workbook data.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Threading;

public sealed class CpuTrace : IDisposable
{
    private readonly Process process;
    private readonly ManualResetEvent stop = new ManualResetEvent(false);
    private readonly ManualResetEvent ready = new ManualResetEvent(false);
    private readonly Thread thread;
    private readonly List<string> samples = new List<string>();

    public CpuTrace(int pid)
    {
        process = Process.GetProcessById(pid);
        thread = new Thread(Sample) { IsBackground = true };
        thread.Start();
        ready.WaitOne();
    }

    private void Sample()
    {
        var baseline = process.TotalProcessorTime;
        var timer = Stopwatch.StartNew();
        ready.Set();
        do
        {
            process.Refresh();
            var cpu = process.TotalProcessorTime - baseline;
            samples.Add(timer.ElapsedMilliseconds + "," + (long)cpu.TotalMilliseconds);
        }
        while (!stop.WaitOne(25));
    }

    public void Save(string path)
    {
        stop.Set();
        thread.Join();
        using (var file = new StreamWriter(path))
        {
            file.WriteLine("elapsed_ms,cpu_ms");
            foreach (string sample in samples) file.WriteLine(sample);
        }
    }

    public void Dispose()
    {
        stop.Set();
        thread.Join();
        ready.Dispose();
        stop.Dispose();
        process.Dispose();
    }
}
