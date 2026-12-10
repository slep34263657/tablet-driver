using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Numerics;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Runtime.Loader;
using System.Text;
using System.Text.Json;
using OpenTabletDriver.Plugin;
using OpenTabletDriver.Plugin.Attributes;
using OpenTabletDriver.Plugin.Output;
using OpenTabletDriver.Plugin.Tablet;

namespace OtdBridge
{
    internal sealed class MutableTabletReport : ITabletReport
    {
        public byte[] Raw { get; set; } = Array.Empty<byte>();
        public Vector2 Position { get; set; }
        public uint Pressure { get; set; }
        public bool[] PenButtons { get; set; } = new bool[2];
    }

    internal sealed class PluginPropertyDto
    {
        public string name { get; set; } = "";
        public string label { get; set; } = "";
        public string kind { get; set; } = "float"; // "float" | "int" | "bool" | "string"
        public string default_value { get; set; } = "";
        public float min { get; set; } = 0f;
        public float max { get; set; } = 100f;
        public string unit { get; set; } = "";
    }

    internal sealed class PluginDescriptorDto
    {
        public string type_name { get; set; } = "";
        public string display_name { get; set; } = "";
        public string position { get; set; } = "PostTransform";
        public List<PluginPropertyDto> properties { get; set; } = new();
    }

    internal sealed class EnabledPluginRequest
    {
        public string type_name { get; set; } = "";
        public bool enabled { get; set; }
        public Dictionary<string, string> properties { get; set; } = new();
    }

    public static class Bridge
    {
        private static readonly object SyncLock = new();
        private static readonly Dictionary<string, Type> DiscoveredTypes = new();
        private static readonly List<AssemblyLoadContext> Contexts = new();

        private static IPositionedPipelineElement<IDeviceReport>? _pipelineHead;
        private static Vector2 _lastOutput;
        private static bool _hasOutput;
        private static readonly MutableTabletReport _reusableReport = new();
        private static TabletReference? _tabletRef;

        private static void WriteUtf8(string text, IntPtr buf, int cap, out int written)
        {
            byte[] bytes = Encoding.UTF8.GetBytes(text);
            int n = Math.Min(bytes.Length, Math.Max(0, cap - 1));
            if (n > 0 && buf != IntPtr.Zero)
            {
                Marshal.Copy(bytes, 0, buf, n);
                Marshal.WriteByte(buf, n, 0);
            }
            written = n;
        }

        [UnmanagedCallersOnly]
        public static void SetTabletSpecs(float widthMm, float heightMm, float maxX, float maxY, uint maxPressure)
        {
            lock (SyncLock)
            {
                var cfg = new TabletConfiguration
                {
                    Name = "Connected Tablet",
                    DigitizerIdentifiers = new List<DeviceIdentifier>(),
                    Specifications = new TabletSpecifications
                    {
                        Digitizer = new DigitizerSpecifications
                        {
                            Width = widthMm,
                            Height = heightMm,
                            MaxX = maxX,
                            MaxY = maxY
                        },
                        Pen = new PenSpecifications
                        {
                            MaxPressure = maxPressure,
                            ButtonCount = 2
                        }
                    }
                };
                _tabletRef = new TabletReference(cfg, Array.Empty<DeviceIdentifier>());
            }
        }

        [UnmanagedCallersOnly]
        public static int ScanPlugins(IntPtr dirUtf8, IntPtr outJsonBuf, int outJsonCap)
        {
            try
            {
                string dir = Marshal.PtrToStringUTF8(dirUtf8) ?? "";
                var list = new List<PluginDescriptorDto>();

                lock (SyncLock)
                {
                    DiscoveredTypes.Clear();

                    if (Directory.Exists(dir))
                    {
                        foreach (string dll in Directory.EnumerateFiles(dir, "*.dll", SearchOption.AllDirectories))
                        {
                            string fileName = Path.GetFileName(dll);
                            if (fileName.Equals("OpenTabletDriver.Plugin.dll", StringComparison.OrdinalIgnoreCase) ||
                                fileName.Equals("OtdBridge.dll", StringComparison.OrdinalIgnoreCase) ||
                                fileName.Equals("Newtonsoft.Json.dll", StringComparison.OrdinalIgnoreCase))
                            {
                                continue;
                            }

                            try
                            {
                                var alc = new AssemblyLoadContext($"plugin-{Guid.NewGuid():N}", isCollectible: true);
                                Contexts.Add(alc);
                                Assembly asm = alc.LoadFromAssemblyPath(Path.GetFullPath(dll));

                                Type[] types;
                                try
                                {
                                    types = asm.GetExportedTypes();
                                }
                                catch (ReflectionTypeLoadException rtle)
                                {
                                    types = rtle.Types.Where(t => t != null).Cast<Type>().ToArray();
                                }

                                foreach (Type t in types)
                                {
                                    if (t.IsAbstract || t.IsInterface)
                                        continue;
                                    if (t.GetCustomAttribute<PluginIgnoreAttribute>() != null)
                                        continue;
                                    if (!typeof(IPositionedPipelineElement<IDeviceReport>).IsAssignableFrom(t))
                                        continue;
                                    if (t.GetConstructor(Type.EmptyTypes) == null)
                                        continue;

                                    string fullName = t.FullName ?? t.Name;
                                    DiscoveredTypes[fullName] = t;

                                    string displayName = t.GetCustomAttribute<PluginNameAttribute>()?.Name ?? t.Name;
                                    string posStr = "PostTransform";
                                    try
                                    {
                                        if (Activator.CreateInstance(t) is IPositionedPipelineElement<IDeviceReport> inst)
                                        {
                                            posStr = inst.Position.ToString();
                                        }
                                    }
                                    catch { }

                                    var dto = new PluginDescriptorDto
                                    {
                                        type_name = fullName,
                                        display_name = displayName,
                                        position = posStr,
                                    };

                                    foreach (PropertyInfo prop in t.GetProperties(BindingFlags.Public | BindingFlags.Instance))
                                    {
                                        if (!prop.CanWrite || !prop.CanRead)
                                            continue;
                                        var propAttr = prop.GetCustomAttribute<PropertyAttribute>();
                                        if (propAttr == null)
                                            continue;

                                        var slider = prop.GetCustomAttribute<SliderPropertyAttribute>();
                                        var defAttr = prop.GetCustomAttribute<DefaultPropertyValueAttribute>();
                                        var unitAttr = prop.GetCustomAttribute<UnitAttribute>();

                                        string kind = "string";
                                        if (prop.PropertyType == typeof(bool)) kind = "bool";
                                        else if (prop.PropertyType == typeof(int) || prop.PropertyType == typeof(long)) kind = "int";
                                        else if (prop.PropertyType == typeof(float) || prop.PropertyType == typeof(double)) kind = "float";

                                        string defVal = defAttr?.Value != null
                                            ? Convert.ToString(defAttr.Value, CultureInfo.InvariantCulture) ?? ""
                                            : (kind == "bool" ? "false" : kind == "string" ? "" : "0");

                                        float minV = 0f;
                                        float maxV = 100f;
                                        if (slider != null)
                                        {
                                            minV = slider.Min;
                                            maxV = slider.Max;
                                            if (string.IsNullOrEmpty(defVal) || defVal == "0")
                                            {
                                                defVal = slider.DefaultValue.ToString(CultureInfo.InvariantCulture);
                                            }
                                        }

                                        dto.properties.Add(new PluginPropertyDto
                                        {
                                            name = prop.Name,
                                            label = string.IsNullOrWhiteSpace(propAttr.DisplayName) ? prop.Name : propAttr.DisplayName,
                                            kind = kind,
                                            default_value = defVal,
                                            min = minV,
                                            max = maxV,
                                            unit = unitAttr?.Unit ?? "",
                                        });
                                    }

                                    list.Add(dto);
                                }
                            }
                            catch
                            {
                                // Skip incompatible/non-.NET DLLs cleanly
                            }
                        }
                    }
                }

                string json = JsonSerializer.Serialize(list);
                WriteUtf8(json, outJsonBuf, outJsonCap, out int written);
                return written;
            }
            catch
            {
                return -1;
            }
        }

        [UnmanagedCallersOnly]
        public static int ConfigurePipeline(IntPtr configJsonUtf8)
        {
            try
            {
                string json = Marshal.PtrToStringUTF8(configJsonUtf8) ?? "[]";
                var reqs = JsonSerializer.Deserialize<List<EnabledPluginRequest>>(json) ?? new();

                lock (SyncLock)
                {
                    var instances = new List<IPositionedPipelineElement<IDeviceReport>>();

                    foreach (var req in reqs)
                    {
                        if (!req.enabled) continue;
                        if (!DiscoveredTypes.TryGetValue(req.type_name, out Type? t)) continue;

                        if (Activator.CreateInstance(t) is not IPositionedPipelineElement<IDeviceReport> elem)
                            continue;

                        // Inject [TabletReference] if the plugin expects it
                        if (_tabletRef != null)
                        {
                            foreach (PropertyInfo p in t.GetProperties(BindingFlags.Public | BindingFlags.Instance))
                            {
                                if (p.CanWrite && p.PropertyType == typeof(TabletReference) &&
                                    p.GetCustomAttribute<TabletReferenceAttribute>() != null)
                                {
                                    p.SetValue(elem, _tabletRef);
                                }
                            }
                        }

                        // Apply user property values
                        foreach (var kv in req.properties)
                        {
                            PropertyInfo? prop = t.GetProperty(kv.Key, BindingFlags.Public | BindingFlags.Instance);
                            if (prop == null || !prop.CanWrite) continue;
                            try
                            {
                                object? parsed = ParsePropertyValue(prop.PropertyType, kv.Value);
                                if (parsed != null)
                                    prop.SetValue(elem, parsed);
                            }
                            catch { }
                        }

                        instances.Add(elem);
                    }

                    if (instances.Count == 0)
                    {
                        _pipelineHead = null;
                        return 0;
                    }

                    for (int i = 0; i < instances.Count - 1; i++)
                    {
                        var next = instances[i + 1];
                        instances[i].Emit += r => next.Consume(r);
                    }

                    instances[^1].Emit += report =>
                    {
                        if (report is ITabletReport tr)
                        {
                            _lastOutput = tr.Position;
                            _hasOutput = true;
                        }
                    };

                    _pipelineHead = instances[0];
                    return instances.Count;
                }
            }
            catch
            {
                return -1;
            }
        }

        [UnmanagedCallersOnly]
        public static unsafe int ProcessReport(
            float inX,
            float inY,
            uint pressure,
            uint buttons,
            float* outX,
            float* outY)
        {
            var head = _pipelineHead;
            if (head == null)
            {
                *outX = inX;
                *outY = inY;
                return 0;
            }

            _reusableReport.Position = new Vector2(inX, inY);
            _reusableReport.Pressure = pressure;
            _reusableReport.PenButtons[0] = (buttons & 1) != 0;
            _reusableReport.PenButtons[1] = (buttons & 2) != 0;

            _hasOutput = false;
            try
            {
                head.Consume(_reusableReport);
            }
            catch
            {
                *outX = inX;
                *outY = inY;
                return -1;
            }

            if (_hasOutput)
            {
                *outX = _lastOutput.X;
                *outY = _lastOutput.Y;
                return 1;
            }

            *outX = inX;
            *outY = inY;
            return 0;
        }

        private static object? ParsePropertyValue(Type target, string value)
        {
            if (target == typeof(string)) return value;
            if (target == typeof(bool) && bool.TryParse(value, out bool b)) return b;
            if (target == typeof(int) && int.TryParse(value, NumberStyles.Any, CultureInfo.InvariantCulture, out int i)) return i;
            if (target == typeof(long) && long.TryParse(value, NumberStyles.Any, CultureInfo.InvariantCulture, out long l)) return l;
            if (target == typeof(float) && float.TryParse(value, NumberStyles.Any, CultureInfo.InvariantCulture, out float f)) return f;
            if (target == typeof(double) && double.TryParse(value, NumberStyles.Any, CultureInfo.InvariantCulture, out double d)) return d;
            return null;
        }
    }
}
