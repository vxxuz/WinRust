// Headless CPU temperature sensor daemon for WinRust Dynamic Island.
// Uses LibreHardwareMonitorLib.dll + signed PawnIO driver under LocalSystem,
// publishing sanitized Celsius readings into read-only shared memory `Global\WinRust_LHM_Temp`.
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using LibreHardwareMonitor.Hardware;

internal static class WinRustLhmSensor
{
    private const uint MAGIC = 0x574C484D; // "WLHM"
    private const uint VERSION = 1;
    private const uint PAGE_READWRITE = 0x04;
    private const uint FILE_MAP_ALL_ACCESS = 0x000F001F;
    private const uint SDDL_REVISION_1 = 1;
    private const string SHM_NAME = @"Global\WinRust_LHM_Temp";
    private const string MUTEX_NAME = @"Global\WinRust_LHM_Sensor_Single";
    private const string LOG_PATH = @"C:\ProgramData\plugin-launcher\lhm-sensor.log";

    [StructLayout(LayoutKind.Sequential)]
    private struct SECURITY_ATTRIBUTES
    {
        public int nLength;
        public IntPtr lpSecurityDescriptor;
        public int bInheritHandle;
    }

    [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool ConvertStringSecurityDescriptorToSecurityDescriptorW(
        string StringSecurityDescriptor,
        uint StringSDRevision,
        out IntPtr SecurityDescriptor,
        out uint SecurityDescriptorSize);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr LocalFree(IntPtr hMem);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern IntPtr CreateFileMappingW(
        IntPtr hFile,
        ref SECURITY_ATTRIBUTES lpFileMappingAttributes,
        uint flProtect,
        uint dwMaximumSizeHigh,
        uint dwMaximumSizeLow,
        string lpName);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr MapViewOfFile(
        IntPtr hFileMappingObject,
        uint dwDesiredAccess,
        uint dwFileOffsetHigh,
        uint dwFileOffsetLow,
        UIntPtr dwNumberOfBytesToMap);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool UnmapViewOfFile(IntPtr lpBaseAddress);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    [DllImport("kernel32.dll")]
    private static extern ulong GetTickCount64();

    private static void Log(string msg)
    {
        try
        {
            string dir = Path.GetDirectoryName(LOG_PATH);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            File.AppendAllText(LOG_PATH,
                "[" + DateTime.UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ") + "] " + msg + Environment.NewLine);
        }
        catch { }
    }

    private static int CpuPriority(HardwareType hwType, string name)
    {
        string low = (name ?? "").ToLowerInvariant();
        if (hwType == HardwareType.Cpu)
        {
            if (low.Contains("tctl/tdie") || low.Contains("cpu package") || low == "package" || low.Contains("core max"))
                return 5;
            if (low.Contains("tdie") || low.Contains("tctl") || low.Contains("ccd") || low.Contains("core average"))
                return 4;
            if (low.Contains("cpu") || low.Contains("core"))
                return 3;
            return 2;
        }
        if ((hwType == HardwareType.Motherboard || hwType == HardwareType.SuperIO) && low.Contains("cpu"))
            return 1;
        return 0;
    }

    private static void ScanHardware(IHardware hw, ref int bestPrio, ref float bestTemp)
    {
        try { hw.Update(); } catch { return; }
        foreach (ISensor s in hw.Sensors)
        {
            if (s.SensorType != SensorType.Temperature || !s.Value.HasValue)
                continue;
            float v = s.Value.Value;
            if (float.IsNaN(v) || float.IsInfinity(v) || v < 1.0f || v > 125.0f)
                continue;
            int p = CpuPriority(hw.HardwareType, s.Name);
            if (p > 0 && (p > bestPrio || (p == bestPrio && v > bestTemp)))
            {
                bestPrio = p;
                bestTemp = v;
            }
        }
        foreach (IHardware sub in hw.SubHardware)
            ScanHardware(sub, ref bestPrio, ref bestTemp);
    }

    private static void WriteShm(IntPtr view, float cpuTemp)
    {
        byte[] buf = new byte[32];
        Buffer.BlockCopy(BitConverter.GetBytes(MAGIC), 0, buf, 0, 4);
        Buffer.BlockCopy(BitConverter.GetBytes(VERSION), 0, buf, 4, 4);
        Buffer.BlockCopy(BitConverter.GetBytes(GetTickCount64()), 0, buf, 8, 8);
        Buffer.BlockCopy(BitConverter.GetBytes(cpuTemp), 0, buf, 16, 4);
        Buffer.BlockCopy(BitConverter.GetBytes(float.NaN), 0, buf, 20, 4);
        Marshal.Copy(buf, 0, view, 32);
    }

    [STAThread]
    private static void Main()
    {
        bool createdNew;
        using (var mutex = new Mutex(true, MUTEX_NAME, out createdNew))
        {
            if (!createdNew)
                return;

            IntPtr sd = IntPtr.Zero;
            IntPtr mapping = IntPtr.Zero;
            IntPtr view = IntPtr.Zero;
            Computer computer = null;
            try
            {
                // SYSTEM & Administrators: full access; Everyone: read-only access
                uint sdSize;
                if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
                        "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;WD)", SDDL_REVISION_1, out sd, out sdSize))
                {
                    Log("ConvertStringSecurityDescriptor failed: " + Marshal.GetLastWin32Error());
                    return;
                }

                var sa = new SECURITY_ATTRIBUTES
                {
                    nLength = Marshal.SizeOf(typeof(SECURITY_ATTRIBUTES)),
                    lpSecurityDescriptor = sd,
                    bInheritHandle = 0
                };

                mapping = CreateFileMappingW(new IntPtr(-1), ref sa, PAGE_READWRITE, 0, 32, SHM_NAME);
                if (mapping == IntPtr.Zero)
                {
                    Log("CreateFileMappingW failed: " + Marshal.GetLastWin32Error());
                    return;
                }

                view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, new UIntPtr(32));
                if (view == IntPtr.Zero)
                {
                    Log("MapViewOfFile failed: " + Marshal.GetLastWin32Error());
                    return;
                }

                computer = new Computer
                {
                    IsCpuEnabled = true,
                    IsMotherboardEnabled = true,
                    IsGpuEnabled = false,
                    IsMemoryEnabled = false,
                    IsStorageEnabled = false,
                    IsNetworkEnabled = false,
                    IsControllerEnabled = false,
                    IsBatteryEnabled = false,
                    IsPsuEnabled = false
                };
                computer.Open();
                bool loggedFirst = false;

                while (true)
                {
                    int bestPrio = 0;
                    float bestTemp = float.NaN;
                    foreach (IHardware hw in computer.Hardware)
                        ScanHardware(hw, ref bestPrio, ref bestTemp);

                    WriteShm(view, bestPrio > 0 ? bestTemp : float.NaN);

                    if (!loggedFirst && bestPrio > 0)
                    {
                        loggedFirst = true;
                        Log("Live CPU temp active: " + bestTemp.ToString("F1") + " C (prio=" + bestPrio + ")");
                    }
                    Thread.Sleep(1500);
                }
            }
            catch (Exception ex)
            {
                Log("Unhandled error: " + ex);
            }
            finally
            {
                try { if (computer != null) computer.Close(); } catch { }
                if (view != IntPtr.Zero) UnmapViewOfFile(view);
                if (mapping != IntPtr.Zero) CloseHandle(mapping);
                if (sd != IntPtr.Zero) LocalFree(sd);
            }
        }
    }
}
