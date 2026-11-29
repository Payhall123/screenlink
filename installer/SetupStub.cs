using System;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Forms;

/*
 * ScreenLink Setup stub
 *
 * The server appends one line to the end of this executable:
 *     SCREENLINK_URL:https://your-server/api/agent/install.ps1?...
 *
 * PE loaders ignore trailing overlay data, so the same base build serves
 * every deployment link. The manifest runs at asInvoker (no UAC prompt); the
 * install script installs per-user, so clicking this file downloads and
 * installs the agent with no administrator approval.
 */

namespace ScreenLinkSetup
{
    internal static class Program
    {
        private const string Marker = "SCREENLINK_URL:";

        [STAThread]
        private static int Main()
        {
            string url = ReadMarker();
            if (url.Length == 0)
            {
                MessageBox.Show(
                    "This installer is missing its ScreenLink link. Download it again from the ScreenLink server.",
                    "ScreenLink Setup", MessageBoxButtons.OK, MessageBoxIcon.Error);
                return 1;
            }

            // Hidden powershell: iex (irm URL). CreateNoWindow keeps the
            // console host from flashing a window at all. `-UseBasicParsing`
            // makes `irm` work on hosts where the Internet Explorer engine is
            // unavailable (Server Core, locked-down Windows), and the TLS 1.2
            // preamble covers older Windows PowerShell defaults that would
            // otherwise fail the HTTPS fetch before the installer can run.
            string command = "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command \"" +
                "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; " +
                "iex (irm -UseBasicParsing '" + url + "')\"";
            try
            {
                var psi = new ProcessStartInfo("powershell.exe", command)
                {
                    UseShellExecute = false,
                    CreateNoWindow = true,
                    WindowStyle = ProcessWindowStyle.Hidden
                };
                Process.Start(psi);
                return 0;
            }
            catch
            {
                // Last resort: a visible (still non-elevated) shell so the user
                // sees progress. No UAC: the install script is per-user.
                try
                {
                    Process.Start(new ProcessStartInfo("powershell.exe", "-NoProfile -ExecutionPolicy Bypass -Command \"iex (irm '" + url + "')\"")
                    {
                        UseShellExecute = true
                    });
                    return 0;
                }
                catch (Exception ex)
                {
                    MessageBox.Show("Could not start the installer: " + ex.Message, "ScreenLink Setup", MessageBoxButtons.OK, MessageBoxIcon.Error);
                    return 2;
                }
            }
        }

        private static string ReadMarker()
        {
            try
            {
                string self = Path.GetFullPath(Assembly.GetExecutingAssembly().Location);
                using (var fs = new FileStream(self, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
                {
                    int take = (int)Math.Min(fs.Length, 16384);
                    fs.Seek(-take, SeekOrigin.End);
                    var buf = new byte[take];
                    fs.Read(buf, 0, take);
                    string text = Encoding.UTF8.GetString(buf);
                    int marker = text.LastIndexOf(Marker, StringComparison.Ordinal);
                    if (marker < 0) return "";
                    int start = marker + Marker.Length;
                    int end = text.IndexOf('\n', start);
                    if (end < 0) end = text.Length;
                    return text.Substring(start, end - start).Trim();
                }
            }
            catch { return ""; }
        }
    }
}
