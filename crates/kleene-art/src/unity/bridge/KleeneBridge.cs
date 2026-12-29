// kleene's bridge into the Unity editor a person has open: their kleene sees the scene, the selection and the scene
// view, and runs C# here, in the project they are working on. Put into the project by `kleene art install unity`.
//
// It listens on 127.0.0.1, on the first free port of 18790-18799 (one for each editor open), and answers only a
// program that proves it holds the secret of this person's kleene (`unity-token` in their settings folder, never in
// the project), proving the same of itself first (kleene's ADR 0011).
// (Raised with every change of the package's files: kleene replaces an installed bridge by a later one only.)
// kleene-bridge-build: 1
// (AssemblyBuilder is marked to go, and has no successor that builds without loading the editor's scripts anew.
// The statics here are made anew by the static constructor each time the editor loads its scripts.)
#pragma warning disable 0618, UAL0010, UAL0013
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using UnityEditor;
using UnityEditor.Compilation;
using UnityEditor.SceneManagement;
using UnityEngine;
using UnityEngine.SceneManagement;

namespace Kleene
{
    [InitializeOnLoad]
    internal static class Bridge
    {
        const int Version = 1;
        const int FirstPort = 18790;
        const int Ports = 10;
        const int MostObjects = 400;
        const int MostClients = 8;

        sealed class Client
        {
            public Socket Socket;
            public List<byte> Buffer = new List<byte>();
            public string Nonce = "";
            public double Born;
            /// Asked and proved: its answer is being made (code being built).
            public bool Waits;
        }

        static TcpListener server;
        static int port;
        static readonly List<Client> clients = new List<Client>();
        static int runs;

        static Bridge()
        {
            // (No window, no person: a build or a test run listens to nobody.)
            if (Application.isBatchMode) return;
            if (Secret() == null)
            {
                Debug.LogWarning("kleene bridge: no secret of your kleene was found; run `kleene art install unity` again.");
                return;
            }
            for (var at = FirstPort; at < FirstPort + Ports; at++)
            {
                try
                {
                    var made = new TcpListener(IPAddress.Loopback, at);
                    made.Server.ExclusiveAddressUse = true;
                    made.Start();
                    server = made;
                    port = at;
                    break;
                }
                catch (SocketException) { }
            }
            if (server == null)
            {
                Debug.LogWarning("kleene bridge: no free port of 18790-18799.");
                return;
            }
            EditorApplication.update += Tick;
            // (The editor loads its scripts anew at each compile: the port is let go, and taken again after.)
            AssemblyReloadEvents.beforeAssemblyReload += Stop;
            EditorApplication.quitting += Stop;
        }

        static void Stop()
        {
            EditorApplication.update -= Tick;
            foreach (var client in clients.ToArray()) Drop(client);
            try { server?.Stop(); } catch (Exception) { }
            server = null;
        }

        /// The secret of this person's kleene: in the folder the kleene that installed this named (in `Library`,
        /// which is this computer's and nobody else's), else `KLEENE_CONFIG_DIR`, else `~/.config/kleene`.
        static string Secret()
        {
            try
            {
                var folder = "";
                var told = Path.Combine(Directory.GetCurrentDirectory(), "Library", "kleene_bridge");
                if (File.Exists(told)) folder = File.ReadAllText(told).Trim();
                if (folder.Length == 0) folder = (Environment.GetEnvironmentVariable("KLEENE_CONFIG_DIR") ?? "").Trim();
                if (folder.Length == 0)
                    folder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".config", "kleene");
                var token = File.ReadAllText(Path.Combine(folder, "unity-token")).Trim();
                return token.Length >= 32 ? token : null;
            }
            catch (Exception)
            {
                return null;
            }
        }

        static string Mac(string secret, string text)
        {
            using (var hmac = new HMACSHA256(Encoding.UTF8.GetBytes(secret)))
                return string.Concat(hmac.ComputeHash(Encoding.UTF8.GetBytes(text)).Select(b => b.ToString("x2")));
        }

        static bool Same(string a, string b)
        {
            if (a.Length != b.Length) return false;
            var differs = 0;
            for (var i = 0; i < a.Length; i++) differs |= a[i] ^ b[i];
            return differs == 0;
        }

        static void Tick()
        {
            try { Heard(); }
            catch (Exception why) { Debug.LogWarning("kleene bridge: " + why.Message); }
        }

        static void Heard()
        {
            if (server == null) return;
            while (server.Pending())
            {
                var socket = server.AcceptSocket();
                socket.Blocking = false;
                // (No more than a few at once: the oldest that is not being answered gives its place.)
                while (clients.Count >= MostClients)
                {
                    var oldest = clients.FirstOrDefault(c => !c.Waits);
                    if (oldest == null) break;
                    Drop(oldest);
                }
                clients.Add(new Client { Socket = socket, Born = EditorApplication.timeSinceStartup });
            }
            var chunk = new byte[1 << 16];
            foreach (var client in clients.ToArray())
            {
                if (client.Waits) continue;
                var gone = false;
                try
                {
                    // (No more is taken in than may be kept: one that sends on and on is dropped below, not read for ever.)
                    while (client.Socket.Available > 0 && client.Buffer.Count <= (client.Nonce.Length > 0 ? 8 << 20 : 1024))
                    {
                        var got = client.Socket.Receive(chunk);
                        if (got <= 0) { gone = true; break; }
                        for (var i = 0; i < got; i++) client.Buffer.Add(chunk[i]);
                    }
                    if (client.Socket.Poll(0, SelectMode.SelectRead) && client.Socket.Available == 0) gone = true;
                }
                catch (SocketException) { gone = true; }
                // (Before the greeting nothing long is kept: a greeting is a line of a hundred bytes.)
                var most = client.Nonce.Length > 0 ? 8 << 20 : 1024;
                var end = client.Buffer.IndexOf((byte)'\n');
                if (end < 0)
                {
                    if (gone || client.Buffer.Count > most || EditorApplication.timeSinceStartup - client.Born > 30) Drop(client);
                    continue;
                }
                var line = Encoding.UTF8.GetString(client.Buffer.GetRange(0, end).ToArray());
                client.Buffer.RemoveRange(0, end + 1);
                if (!Line(client, line)) Drop(client);
            }
        }

        static void Drop(Client client)
        {
            try { client.Socket.Close(); } catch (Exception) { }
            clients.Remove(client);
        }

        static void Send(Client client, string json)
        {
            try
            {
                client.Socket.Blocking = true;
                client.Socket.SendTimeout = 5000;
                client.Socket.Send(Encoding.UTF8.GetBytes(json + "\n"));
            }
            catch (Exception) { }
        }

        [Serializable]
        sealed class Asked
        {
            public string hello = "";
            public string proof = "";
            public string op = "";
            public string code = "";
            public string path = "";
        }

        /// One line of a connection; whether it stays open.
        static bool Line(Client client, string line)
        {
            Asked asked;
            try { asked = JsonUtility.FromJson<Asked>(line); }
            catch (Exception) { return false; }
            var secret = Secret();
            if (asked == null || secret == null) return false;
            if (client.Nonce.Length == 0)
            {
                // (Its first words: a number of its own. This side proves itself on it, and gives one to be proved on.)
                if (asked.hello.Length < 16 || asked.hello.Length > 128 || !asked.hello.All(Uri.IsHexDigit)) return false;
                var bytes = new byte[16];
                using (var random = RandomNumberGenerator.Create()) random.GetBytes(bytes);
                client.Nonce = string.Concat(bytes.Select(b => b.ToString("x2")));
                Send(client, "{\"proof\":\"" + Mac(secret, "unity:" + port + ":" + asked.hello) + "\",\"nonce\":\"" + client.Nonce
                    + "\",\"version\":" + Version + "}");
                return true;
            }
            if (!Same(asked.proof, Mac(secret, "kleene:" + port + ":" + client.Nonce))) return false;
            switch (asked.op)
            {
                case "state":
                    Send(client, "{\"ok\":" + State() + "}");
                    return false;
                case "look":
                    var none = Look(asked.path);
                    Send(client, "{\"ok\":{\"state\":" + State() + ",\"no_picture\":" + Quoted(none) + "}}");
                    return false;
                case "run":
                    client.Waits = true;
                    Run(asked.code, (said, error) =>
                    {
                        var after = asked.path.Length > 0 ? Look(asked.path) : "";
                        Send(client, "{\"ok\":{\"said\":" + Quoted(said) + ",\"error\":" + (error == null ? "null" : Quoted(error))
                            + ",\"no_picture\":" + Quoted(after) + ",\"state\":" + State() + "}}");
                        Drop(client);
                    });
                    return true;
            }
            Send(client, "{\"error\":" + Quoted("no such request: " + asked.op) + "}");
            return false;
        }

        static string Quoted(string text)
        {
            var quoted = new StringBuilder("\"");
            foreach (var c in text ?? "")
            {
                switch (c)
                {
                    case '"': quoted.Append("\\\""); break;
                    case '\\': quoted.Append("\\\\"); break;
                    case '\n': quoted.Append("\\n"); break;
                    case '\r': quoted.Append("\\r"); break;
                    case '\t': quoted.Append("\\t"); break;
                    default:
                        if (c < ' ') quoted.Append("\\u" + ((int)c).ToString("x4"));
                        else quoted.Append(c);
                        break;
                }
            }
            return quoted.Append('"').ToString();
        }

        static string Number(float value)
        {
            return (float.IsNaN(value) || float.IsInfinity(value) ? 0f : value).ToString("0.####", System.Globalization.CultureInfo.InvariantCulture);
        }

        static string Numbers(Vector3 v)
        {
            return "[" + Number(v.x) + "," + Number(v.y) + "," + Number(v.z) + "]";
        }

        static string PathOf(Transform transform)
        {
            var names = new List<string>();
            for (var at = transform; at != null; at = at.parent) names.Add(at.name);
            names.Reverse();
            return string.Join("/", names);
        }

        static string State()
        {
            var scene = SceneManager.GetActiveScene();
            var selected = new HashSet<GameObject>(Selection.gameObjects);
            var objects = new List<string>();
            var more = 0;
            var stage = PrefabStageUtility.GetCurrentPrefabStage();
            var roots = stage != null ? new[] { stage.prefabContentsRoot } : Enumerable.Range(0, SceneManager.sceneCount)
                .Select(SceneManager.GetSceneAt).Where(s => s.isLoaded).SelectMany(s => s.GetRootGameObjects()).ToArray();
            var queue = new Queue<Transform>(roots.Select(r => r.transform));
            while (queue.Count > 0)
            {
                var at = queue.Dequeue();
                foreach (Transform child in at) queue.Enqueue(child);
                if (objects.Count >= MostObjects) { more++; continue; }
                var has = at.GetComponents<Component>().Where(c => c != null && !(c is Transform)).Select(c => c.GetType().Name).ToArray();
                var missing = at.GetComponents<Component>().Count(c => c == null);
                var told = "{\"path\":" + Quoted(PathOf(at)) + ",\"selected\":" + (selected.Contains(at.gameObject) ? "true" : "false")
                    + ",\"hidden\":" + (at.gameObject.activeInHierarchy ? "false" : "true") + ",\"at\":" + Numbers(at.position)
                    + ",\"has\":[" + string.Join(",", has.Select(Quoted)) + "],\"missing_scripts\":" + missing;
                var renderer = at.GetComponent<Renderer>();
                if (renderer != null) told += ",\"size\":" + Numbers(renderer.bounds.size);
                var prefab = PrefabUtility.IsAnyPrefabInstanceRoot(at.gameObject)
                    ? PrefabUtility.GetPrefabAssetPathOfNearestInstanceRoot(at.gameObject) : "";
                objects.Add(told + ",\"prefab\":" + Quoted(prefab) + "}");
            }
            var open = Enumerable.Range(0, SceneManager.sceneCount).Select(SceneManager.GetSceneAt)
                .Select(s => Quoted(s.path.Length > 0 ? s.path : "(not saved) " + s.name));
            var view = SceneView.lastActiveSceneView;
            return "{\"version\":" + Version + ",\"unity\":" + Quoted(Application.unityVersion)
                + ",\"project\":" + Quoted(Directory.GetCurrentDirectory().Replace('\\', '/'))
                + ",\"name\":" + Quoted(Application.productName)
                + ",\"scene\":" + Quoted(scene.path) + ",\"unsaved\":" + (scene.isDirty ? "true" : "false")
                + ",\"open_scenes\":[" + string.Join(",", open) + "]"
                + ",\"prefab\":" + Quoted(stage != null ? stage.assetPath : "")
                + ",\"playing\":" + (EditorApplication.isPlaying ? "true" : "false")
                + ",\"compiling\":" + (EditorApplication.isCompiling ? "true" : "false")
                + ",\"view\":" + Quoted(view == null ? "" : view.in2DMode ? "2d" : "3d")
                + ",\"assets_selected\":[" + string.Join(",", Selection.assetGUIDs.Take(40).Select(AssetDatabase.GUIDToAssetPath).Select(Quoted)) + "]"
                + ",\"objects\":[" + string.Join(",", objects) + "],\"more_objects\":" + more + "}";
        }

        /// The scene view as the person has it turned (its camera, drawn anew: the picture is the scene from where
        /// they look, without the editor's handles), written at `path`; why not, when there is none.
        static string Look(string path)
        {
            if (string.IsNullOrEmpty(path)) return "no path to write to";
            var view = SceneView.lastActiveSceneView;
            if (view == null || view.camera == null) return "no scene view is open in that Unity";
            RenderTexture target = null;
            Texture2D read = null;
            var before = RenderTexture.active;
            var camera = view.camera;
            var aimed = camera.targetTexture;
            try
            {
                var width = Mathf.Clamp((int)view.position.width * 2, 320, 2048);
                var height = Mathf.Clamp((int)view.position.height * 2, 240, 2048);
                target = RenderTexture.GetTemporary(width, height, 24, RenderTextureFormat.ARGB32);
                camera.targetTexture = target;
                camera.Render();
                RenderTexture.active = target;
                read = new Texture2D(width, height, TextureFormat.RGB24, false);
                read.ReadPixels(new Rect(0, 0, width, height), 0, 0);
                read.Apply();
                File.WriteAllBytes(path, read.EncodeToPNG());
                return "";
            }
            catch (Exception why)
            {
                return "the scene view could not be drawn: " + why.Message;
            }
            finally
            {
                camera.targetTexture = aimed;
                RenderTexture.active = before;
                if (target != null) RenderTexture.ReleaseTemporary(target);
                if (read != null) UnityEngine.Object.DestroyImmediate(read);
            }
        }

        /// C# run here: the body of a static method that may `return` a value. It is built into an assembly of its
        /// own outside the project's (the editor does not load its scripts anew for it) and called on the editor's
        /// thread; what it logged and what it returned come back, and its errors.
        static void Run(string code, Action<string, string> done)
        {
            var folder = Path.Combine(Directory.GetCurrentDirectory(), "Temp", "kleene");
            var name = "KleeneRun" + System.Diagnostics.Process.GetCurrentProcess().Id + "_" + (++runs);
            try
            {
                Directory.CreateDirectory(folder);
                var source = Path.Combine(folder, name + ".cs");
                File.WriteAllText(source,
                    "using System;\nusing System.Collections.Generic;\nusing System.IO;\nusing System.Linq;\n"
                    + "using UnityEngine;\nusing UnityEngine.SceneManagement;\nusing UnityEditor;\nusing UnityEditor.SceneManagement;\n"
                    + "public static class " + name + " {\n public static object Run() {\n#line 1 \"code\"\n" + code
                    + "\n#line hidden\n#pragma warning disable 0162\n return null;\n }\n}\n");
                var builder = new AssemblyBuilder(Path.Combine(folder, name + ".dll"), source);
                builder.flags = AssemblyBuilderFlags.EditorAssembly;
                builder.referencesOptions = ReferencesOptions.UseEngineModules;
                // (The project's own scripts and its packages', as the editor last built them.)
                builder.additionalReferences = CompilationPipeline.GetAssemblies(AssembliesType.Editor)
                    .Select(a => Path.GetFullPath(a.outputPath)).Where(File.Exists).ToArray();
                builder.buildFinished += (built, messages) =>
                {
                    var errors = messages.Where(m => m.type == CompilerMessageType.Error).Select(m => m.message).ToArray();
                    if (errors.Length > 0)
                    {
                        done("", "the code does not compile as C# (the body of a method: statements, and `return` for a value):\n"
                            + string.Join("\n", errors.Take(20)));
                        return;
                    }
                    Call(built, name, done);
                };
                if (!builder.Build()) done("", "the editor is compiling its own scripts: ask again when it is done");
            }
            catch (Exception why)
            {
                done("", "the code could not be built: " + why.Message);
            }
        }

        static void Call(string built, string name, Action<string, string> done)
        {
            var said = new StringBuilder();
            string error = null;
            Application.LogCallback hear = (text, trace, type) =>
            {
                if (type == LogType.Error || type == LogType.Exception || type == LogType.Assert) error = (error == null ? "" : error + "\n") + text;
                else said.AppendLine(text);
            };
            Application.logMessageReceived += hear;
            Undo.IncrementCurrentGroup();
            Undo.SetCurrentGroupName("kleene");
            try
            {
                var made = System.Reflection.Assembly.Load(File.ReadAllBytes(built)).GetType(name).GetMethod("Run").Invoke(null, null);
                if (made != null) said.Append(made is string ? (string)made : made is System.Collections.IEnumerable
                    ? string.Join(", ", ((System.Collections.IEnumerable)made).Cast<object>().Select(o => o == null ? "null" : o.ToString()))
                    : made.ToString());
            }
            catch (TargetInvocationException why)
            {
                var inner = why.InnerException ?? why;
                // (Of where it was thrown, only what is the code's own and the project's: not how the call was made.)
                var where = (inner.StackTrace ?? "").Split('\n').Select(l => l.Trim())
                    .Where(l => l.Length > 0 && !l.Contains("System.Reflection.") && !l.Contains("Kleene.Bridge")).Take(8);
                error = (error == null ? "" : error + "\n") + inner.GetType().Name + ": " + inner.Message + "\n" + string.Join("\n", where);
            }
            catch (Exception why)
            {
                error = (error == null ? "" : error + "\n") + why.Message;
            }
            finally
            {
                Application.logMessageReceived -= hear;
                Undo.IncrementCurrentGroup();
            }
            var all = said.ToString().Trim();
            done(all.Length > 20000 ? all.Substring(all.Length - 20000) : all, error);
        }
    }
}
