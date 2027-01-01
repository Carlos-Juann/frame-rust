// Drives Explorer's own context menu, the way a right click does.
using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class Shell
{
    [ComImport, Guid("000214E6-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IShellFolder
    {
        void ParseDisplayName(IntPtr h, IntPtr bc, [MarshalAs(UnmanagedType.LPWStr)] string name, IntPtr eaten, out IntPtr pidl, IntPtr attrs);
        void EnumObjects(IntPtr h, int flags, out IntPtr e);
        void BindToObject(IntPtr pidl, IntPtr bc, ref Guid riid, out IntPtr o);
        void BindToStorage(IntPtr pidl, IntPtr bc, ref Guid riid, out IntPtr o);
        [PreserveSig] int CompareIDs(IntPtr lparam, IntPtr a, IntPtr b);
        void CreateViewObject(IntPtr h, ref Guid riid, out IntPtr o);
        void GetAttributesOf(uint n, IntPtr pidls, ref uint attrs);
        void GetUIObjectOf(IntPtr h, uint n, [MarshalAs(UnmanagedType.LPArray)] IntPtr[] pidls, ref Guid riid, IntPtr reserved, [MarshalAs(UnmanagedType.IUnknown)] out object o);
    }

    [ComImport, Guid("000214f4-0000-0000-c000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IContextMenu2
    {
        [PreserveSig] int QueryContextMenu(IntPtr menu, uint index, uint first, uint last, uint flags);
        [PreserveSig] int InvokeCommand(ref Invoke info);
        [PreserveSig] int GetCommandString(IntPtr id, uint type, IntPtr reserved, IntPtr name, uint max);
        [PreserveSig] int HandleMenuMsg(uint msg, IntPtr wparam, IntPtr lparam);
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Invoke
    {
        public int size; public int mask; public IntPtr hwnd; public IntPtr verb;
        public IntPtr parameters; public IntPtr directory; public int show; public int hotkey; public IntPtr icon;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Msg { public IntPtr hwnd; public uint message; public IntPtr w; public IntPtr l; public uint time; public int x; public int y; }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    static extern void SHParseDisplayName(string name, IntPtr bc, out IntPtr pidl, uint attrsIn, out uint attrsOut);
    [DllImport("shell32.dll", PreserveSig = false)]
    static extern void SHBindToParent(IntPtr pidl, ref Guid riid, [MarshalAs(UnmanagedType.Interface)] out IShellFolder folder, out IntPtr child);
    [DllImport("user32.dll")] static extern IntPtr CreatePopupMenu();
    [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetMenuStringW(IntPtr menu, uint item, StringBuilder text, int max, uint flags);
    [DllImport("user32.dll")] static extern IntPtr GetSubMenu(IntPtr menu, int pos);
    [DllImport("user32.dll")] static extern uint GetMenuItemID(IntPtr menu, int pos);
    [DllImport("user32.dll")] static extern bool PeekMessageW(out Msg msg, IntPtr hwnd, uint min, uint max, uint remove);
    [DllImport("user32.dll")] static extern bool TranslateMessage(ref Msg msg);
    [DllImport("user32.dll")] static extern IntPtr DispatchMessageW(ref Msg msg);
    [DllImport("ole32.dll")] static extern int CoCreateInstance(ref Guid clsid, IntPtr outer, uint context, ref Guid iid, out IntPtr o);

    static void Pump(int ms)
    {
        var end = DateTime.Now.AddMilliseconds(ms);
        Msg m;
        while (DateTime.Now < end)
        {
            while (PeekMessageW(out m, IntPtr.Zero, 0, 0, 1)) { TranslateMessage(ref m); DispatchMessageW(ref m); }
            Thread.Sleep(20);
        }
    }

    static int Find(IntPtr menu, string label)
    {
        for (int i = 0; i < GetMenuItemCount(menu); i++)
        {
            var text = new StringBuilder(260);
            GetMenuStringW(menu, (uint)i, text, 260, 0x400);
            if (text.ToString().Replace("&", "") == label) return i;
        }
        return -1;
    }

    static string Names(IntPtr menu)
    {
        var all = new StringBuilder();
        for (int i = 0; i < GetMenuItemCount(menu); i++)
        {
            var text = new StringBuilder(260);
            GetMenuStringW(menu, (uint)i, text, 260, 0x400);
            if (text.Length > 0) all.Append(text).Append(" / ");
        }
        return all.ToString();
    }

    // Result of activating the class the way Explorer's DelegateExecute does.
    public static string Activate(string clsid)
    {
        var id = new Guid(clsid);
        var iid = new Guid("7F9185B0-CB92-43C5-80A9-92277A4F7B54");
        IntPtr o;
        int hr = CoCreateInstance(ref id, IntPtr.Zero, 4, ref iid, out o);
        if (o != IntPtr.Zero) Marshal.Release(o);
        return "0x" + hr.ToString("X8");
    }

    public static string Add(string[] files, string playlist)
    {
        string result = "";
        var thread = new Thread(() =>
        {
            try { result = Run(files, playlist); }
            catch (Exception e) { result = e.Message; }
        });
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        thread.Join();
        return result;
    }

    static string Run(string[] files, string playlist)
    {
        var folderId = typeof(IShellFolder).GUID;
        IShellFolder folder = null;
        var children = new IntPtr[files.Length];
        for (int i = 0; i < files.Length; i++)
        {
            IntPtr pidl; uint attrs;
            SHParseDisplayName(files[i], IntPtr.Zero, out pidl, 0, out attrs);
            SHBindToParent(pidl, ref folderId, out folder, out children[i]);
        }
        var menuId = new Guid("000214e4-0000-0000-c000-000000000046");
        object o;
        folder.GetUIObjectOf(IntPtr.Zero, (uint)files.Length, children, ref menuId, IntPtr.Zero, out o);
        var context = (IContextMenu2)o;
        var menu = CreatePopupMenu();
        context.QueryContextMenu(menu, 0, 1, 0x7FFF, 4);
        int at = Find(menu, "Agregar a frame-rust lite");
        if (at < 0) return "no entry in: " + Names(menu);
        var sub = GetSubMenu(menu, at);
        context.HandleMenuMsg(0x117, sub, (IntPtr)at);
        int entry = Find(sub, playlist);
        if (entry < 0) return "no '" + playlist + "' in: " + Names(sub);
        var info = new Invoke { size = Marshal.SizeOf(typeof(Invoke)), verb = (IntPtr)(GetMenuItemID(sub, entry) - 1), show = 1 };
        int hr = context.InvokeCommand(ref info);
        Pump(6000);
        return "invoked 0x" + hr.ToString("X8");
    }
}
