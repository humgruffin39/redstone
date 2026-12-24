package rdk;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.BufferedReader;
import java.io.BufferedWriter;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStreamWriter;
import java.io.Writer;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutionException;
import net.minecraft.server.MinecraftServer;

/**
 * One JSON request per line on 127.0.0.1, one JSON reply per line. Requests run one at a time on the
 * server thread between game ticks, so the world changes under none of them.
 */
final class Control implements Runnable {
    private final MinecraftServer server;
    private final int port;

    private Control(MinecraftServer server, int port) {
        this.server = server;
        this.port = port;
    }

    /** Stops the server once the process that started it is gone, however that ended. */
    private static void followParent(MinecraftServer server) {
        long parent = Long.getLong("rdk.parent", 0L);
        if (parent != 0) {
            ProcessHandle.of(parent)
                    .map(ProcessHandle::onExit)
                    .orElseGet(() -> CompletableFuture.completedFuture(null))
                    .thenRun(() -> server.halt(false));
        }
    }

    static void start(MinecraftServer server) {
        followParent(server);
        int port = Integer.getInteger("rdk.port", 0);
        if (port == 0) {
            Rdk.LOG.warn("rdk.port is not set; the bench is not listening");
            return;
        }
        Thread t = new Thread(new Control(server, port), "rdk-control");
        t.setDaemon(true);
        t.start();
    }

    @Override
    public void run() {
        // Fabric's downloaded launcher sets `java.net.preferIPv6Addresses`, which can make `getLoopbackAddress` ::1.
        byte[] loopback = {127, 0, 0, 1};
        try (ServerSocket listener = new ServerSocket(port, 1, InetAddress.getByAddress(loopback))) {
            Rdk.LOG.info("rdk listening on {}", port);
            while (true) {
                try (Socket socket = listener.accept()) {
                    socket.setTcpNoDelay(true);
                    serve(socket);
                } catch (IOException e) {
                    Rdk.LOG.warn("rdk connection closed: {}", e.toString());
                }
            }
        } catch (IOException e) {
            Rdk.LOG.error("rdk cannot listen on {}", port, e);
        }
    }

    private void serve(Socket socket) throws IOException {
        BufferedReader in = new BufferedReader(new InputStreamReader(socket.getInputStream(), StandardCharsets.UTF_8));
        Writer out = new BufferedWriter(new OutputStreamWriter(socket.getOutputStream(), StandardCharsets.UTF_8), 1 << 16);
        String line;
        while ((line = in.readLine()) != null) {
            JsonObject reply = new JsonObject();
            try {
                JsonObject req = JsonParser.parseString(line).getAsJsonObject();
                reply.add("id", req.get("id"));
                CompletableFuture<JsonElement> done = new CompletableFuture<>();
                server.execute(() -> {
                    try {
                        Ops.dispatch(req, done);
                    } catch (Throwable e) {
                        done.completeExceptionally(e);
                    }
                });
                reply.add("result", done.get());
            } catch (ExecutionException e) {
                reply.addProperty("error", message(e.getCause()));
            } catch (Exception e) {
                reply.addProperty("error", message(e));
            }
            out.write(reply.toString());
            out.write('\n');
            out.flush();
        }
    }

    private static String message(Throwable e) {
        String m = e.getMessage();
        return m == null || m.isBlank() ? e.toString() : m;
    }
}
