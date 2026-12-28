package org.cadcraft.viewer;

import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.Locale;

/**
 * Shows the viewer (the native library) and gives it the drawings to open: those chosen in
 * Android's file picker and those another app opens with this one. Each is copied into the app's
 * cache, the only place the library reads; the original is never written.
 */
public final class MainActivity extends NativeActivity {
    private static final int PICK = 1;

    static {
        // NativeActivity loads it too, but only after a first intent may have arrived.
        System.loadLibrary("cadcraft_android");
    }

    static native void opened(String path);

    static native void failed(String why);

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (state == null) {
            view(getIntent());
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        view(intent);
    }

    /** Called by the library, on its own thread. */
    public void pick() {
        runOnUiThread(() -> {
            // DWG and DXF have no type every file app knows, so all files are listed.
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
            try {
                startActivityForResult(i, PICK);
            } catch (ActivityNotFoundException e) {
                failed("This device has no app to choose a file with");
            }
        });
    }

    /** The program that reads DWG files. Called by the library, on its own thread. */
    public String worker() {
        return getApplicationInfo().nativeLibraryDir + "/libdwg_worker.so";
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == PICK && result == RESULT_OK && data != null) {
            fetch(data.getData());
        }
    }

    /** Open what another app opens or shares with this one. */
    private void view(Intent intent) {
        if (intent == null) {
            return;
        }
        if (Intent.ACTION_VIEW.equals(intent.getAction())) {
            fetch(intent.getData());
        } else if (Intent.ACTION_SEND.equals(intent.getAction())) {
            fetch((Uri) intent.getParcelableExtra(Intent.EXTRA_STREAM));
        }
    }

    private void fetch(Uri uri) {
        if (uri == null) {
            return;
        }
        // A drawing in the cloud may take a while.
        new Thread(() -> {
            try {
                opened(copy(uri).getPath());
            } catch (IOException | RuntimeException e) {
                failed("The file could not be read: " + e.getMessage());
            }
        }, "cadcraft-copy").start();
    }

    private synchronized File copy(Uri uri) throws IOException {
        File folder = new File(getCacheDir(), "drawing");
        File[] old = folder.listFiles();
        if (old != null) {
            for (File f : old) {
                f.delete();
            }
        }
        if (!folder.isDirectory() && !folder.mkdirs()) {
            throw new IOException("no room in the app's cache");
        }
        File to = new File(folder, name(uri));
        try (InputStream in = getContentResolver().openInputStream(uri); OutputStream out = new FileOutputStream(to)) {
            if (in == null) {
                throw new IOException("it is empty");
            }
            byte[] part = new byte[1 << 16];
            for (int n = in.read(part); n >= 0; n = in.read(part)) {
                out.write(part, 0, n);
            }
        }
        return typed(to);
    }

    /** The library goes by the name's ending; some apps leave it out, so the contents give it. */
    private static File typed(File f) throws IOException {
        String name = f.getName().toLowerCase(Locale.ROOT);
        if (name.endsWith(".dwg") || name.endsWith(".dxf")) {
            return f;
        }
        byte[] start = new byte[4096];
        int n;
        try (InputStream in = new FileInputStream(f)) {
            n = in.read(start);
        }
        String text = new String(start, 0, Math.max(n, 0), StandardCharsets.ISO_8859_1);
        String ending;
        if (text.matches("(?s)AC(10|1\\.|2\\.).*")) {
            ending = ".dwg";
        } else if (text.startsWith("AutoCAD Binary DXF") || text.contains("SECTION")) {
            ending = ".dxf";
        } else {
            throw new IOException(f.getName() + " is not a DWG or DXF drawing");
        }
        File to = new File(f.getParentFile(), f.getName() + ending);
        return f.renameTo(to) ? to : f;
    }

    /** The file's own name, without anything that would lead out of the folder. */
    private String name(Uri uri) {
        String name = null;
        if ("content".equals(uri.getScheme())) {
            try (Cursor c = getContentResolver().query(uri, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
                if (c != null && c.moveToFirst()) {
                    name = c.getString(0);
                }
            }
        }
        if (name == null) {
            name = uri.getLastPathSegment();
        }
        name = name == null ? "" : name.substring(name.lastIndexOf('/') + 1);
        return name.isEmpty() || name.equals(".") || name.equals("..") ? "drawing.dwg" : name;
    }
}
