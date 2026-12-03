import com.google.gson.*;
import com.google.gson.stream.*;
import java.io.*;
import java.math.BigDecimal;
import java.net.*;
import java.nio.*;
import java.nio.charset.*;
import java.nio.file.*;
import java.sql.*;
import java.time.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.*;

/** Private, framed stdio JDBC bridge. This is process isolation, not a sandbox. */
public final class JdbcWorker {
  static final Gson GSON = new GsonBuilder().serializeNulls().disableHtmlEscaping().create();
  static final DataOutputStream OUT =
      new DataOutputStream(new FileOutputStream(FileDescriptor.out));
  static final DataInputStream IN = new DataInputStream(new FileInputStream(FileDescriptor.in));
  static final ExecutorService JDBC = Executors.newSingleThreadExecutor();
  static final ExecutorService CONTROL = Executors.newCachedThreadPool();
  static final ScheduledExecutorService TIMERS =
      Executors.newSingleThreadScheduledExecutor(
          r -> {
            Thread t = new Thread(r, "jdbc-deadline");
            t.setDaemon(true);
            return t;
          });
  static final AtomicBoolean BUSY = new AtomicBoolean();
  static final AtomicReference<Operation> ACTIVE = new AtomicReference<>();
  static final List<String> SECRETS = new CopyOnWriteArrayList<>();
  static volatile Connection connection;
  static volatile String tx = "unknown";
  static volatile boolean closed;
  static volatile boolean broken;
  static String product = "";
  static boolean cassandraTextAdapter;
  static int maxFrame;
  static Cursor cursor;
  static long nextResult = 1;
  static CallableStatement callable;
  static String callId;
  static final Map<String, Cursor> callCursors = new LinkedHashMap<>();
  static URLClassLoader driverLoader;
  static final String APPLY_SAVEPOINT = "JDBC_APPLY_" + UUID.randomUUID().toString().replace("-", "").substring(0,16);

  static final class Operation {
    final String id;
    volatile Statement statement;
    volatile boolean cancelled;
    volatile boolean timedOut;
    volatile boolean implicitCommitPossible;
    volatile boolean cleanupUncertain;
    boolean recovered;

    Operation(String id) {
      this.id = id;
    }
  }

  static final class Problem extends Exception {
    final String kind;
    final boolean known;

    Problem(String kind, String message) {
      this(kind, message, true);
    }

    Problem(String kind, String message, boolean known) {
      super(message);
      this.kind = kind;
      this.known = known;
    }
  }

  static final class Cursor {
    final String id;
    final ResultSet rows;
    final Statement statement;
    final JsonArray columns;
    final int pageRows, maxCell, maxPage;
    final long rowLimit;
    final long queryTimeout;
    long count;
    JsonArray lookahead;
    boolean end;
    boolean checkMore = true;
    boolean fromCall;

    Cursor(ResultSet rows, Statement statement, JsonObject options) throws Exception {
      this.id = Long.toString(nextResult++);
      this.rows = rows;
      this.statement = statement;
      this.columns = columns(rows.getMetaData());
      pageRows = integer(options, "page_rows", 1, 1000);
      maxCell = integer(options, "max_cell_bytes", 1, maxFrame);
      maxPage = integer(options, "max_page_bytes", 1, maxFrame - 4096);
      rowLimit = number(options, "row_limit", 1, Integer.MAX_VALUE - 1);
      queryTimeout = number(options, "query_timeout_ms", 0, Integer.MAX_VALUE);
      if (maxCell > maxPage)
        throw new Problem("invalid_argument", "cell budget exceeds page budget");
    }
  }

  public static void main(String[] args) throws Exception {
    maxFrame = args.length == 1 ? Integer.parseInt(args[0]) : 8388608;
    if (maxFrame < 4096 || maxFrame > 67108864) throw new IllegalArgumentException("frame limit");
    // Vendor driver output must never corrupt protocol or leak credentials.
    System.setOut(new PrintStream(OutputStream.nullOutputStream()));
    System.setErr(new PrintStream(OutputStream.nullOutputStream()));
    java.util.logging.LogManager.getLogManager().reset();
    send(
        object(
            "version",
            1,
            "kind",
            "hello",
            "worker_version",
            "0.1.0",
            "java_version",
            System.getProperty("java.version"),
            "max_frame_bytes",
            maxFrame));
    try {
      while (!closed) {
        JsonObject request = readFrame();
        if (request == null) break;
        if (integer(request, "version", 1, 1) != 1) throw new IOException("version");
        String id = string(request, "id");
        if (!id.matches("[1-9][0-9]{0,19}")) throw new IOException("request id");
        String op = string(request, "op");
        JsonObject body = request.getAsJsonObject("body");
        if (op.equals("cancel")) {
          CONTROL.submit(() -> cancel(id, body));
          continue;
        }
        if (!BUSY.compareAndSet(false, true)) {
          failure(id, new Problem("busy", "another operation is active"));
          continue;
        }
        Operation operation = new Operation(id);
        ACTIVE.set(operation);
        JDBC.submit(
            () -> {
              try {
                JsonObject result = dispatch(op, body, operation);
                finish(operation);
                success(id, result);
              } catch (Throwable error) {
                if (!operation.recovered) cleanupAfterFailure(op, error);
                finish(operation);
                failure(id, error, operation);
              }
            });
      }
    } catch (Throwable ignored) {
    } finally {
      Operation operation = ACTIVE.get();
      if (operation != null && operation.statement != null) {
        try {
          operation.statement.cancel();
        } catch (Exception ignored) {
        }
      }
      JDBC.shutdown();
      JDBC.awaitTermination(2, TimeUnit.SECONDS);
      cleanupConnection();
      CONTROL.shutdownNow();
      JDBC.shutdownNow();
    }
  }

  static JsonObject dispatch(String op, JsonObject body, Operation operation) throws Exception {
    if (op.equals("connect")) return connect(body);
    if (connection == null || closed) throw new Problem("closed", "connection is closed");
    if (tx.equals("manual_failed") && !Set.of("rollback", "close", "close_result", "call_close", "call_cursor_close").contains(op))
      throw new Problem("invalid_argument", "rollback the failed transaction before continuing");
    return switch (op) {
      case "execute" -> execute(body, operation);
      case "worksheet_capabilities" -> worksheetCapabilities();
      case "transaction_support" -> {
        noCursor();
        String support = "unknown";
        try { support = connection.getMetaData().supportsTransactions() ? "supported" : "unsupported"; }
        catch (SQLFeatureNotSupportedException ignored) { }
        yield object("transactions", support);
      }
      case "apply" -> apply(body, operation);
      case "call" -> call(body, operation);
      case "call_fetch" -> {
        Cursor c = callCursors.get(string(body, "result_id"));
        if (c == null) throw new Problem("invalid_argument", "stale call result");
        operation.statement = callable;
        ScheduledFuture<?> timer = deadline(operation, c.queryTimeout);
        try { yield page(c, integer(body, "page_rows", 1, c.pageRows)); }
        finally { if (timer != null) timer.cancel(false); }
      }
      case "call_cursor_close" -> {
        Cursor c = callCursors.get(string(body, "result_id"));
        if (c == null) throw new Problem("invalid_argument", "stale call result");
        closeCallCursor(c); yield object();
      }
      case "call_close" -> {
        if (callable == null || !Objects.equals(callId, string(body, "call_id")))
          throw new Problem("invalid_argument", "stale call");
        closeCall(); yield object();
      }
      case "fetch" -> {
        requireCursor(string(body, "result_id"));
        operation.statement = cursor.statement;
        ScheduledFuture<?> timer = deadline(operation, cursor.queryTimeout);
        try {
          yield page(cursor, integer(body, "page_rows", 1, cursor.pageRows));
        } finally {
          if (timer != null) timer.cancel(false);
        }
      }
      case "close_result" -> {
        requireCursor(string(body, "result_id"));
        closeCursor();
        yield object();
      }
      case "metadata" -> metadata(body, operation);
      case "set_auto_commit" -> {
        noCursor();
        boolean enabled = body.get("enabled").getAsBoolean();
        if (enabled == connection.getAutoCommit()) {
          if (!tx.equals("unknown")) yield object();
          throw new Problem("unsupported", "transaction state is unknown");
        }
        if (enabled && !connection.getAutoCommit() && !tx.equals("manual_idle"))
          throw new Problem("invalid_argument", "commit or rollback before enabling auto-commit");
        connection.setAutoCommit(enabled);
        if (connection.getAutoCommit() != enabled)
          throw new Problem("unsupported", "driver did not switch transaction mode");
        tx = enabled ? "auto_commit" : "manual_idle";
        yield object();
      }
      case "commit" -> {
        noCursor();
        if (tx.equals("manual_failed"))
          throw new Problem(
              "invalid_argument", "rollback the failed transaction before continuing");
        if (connection.getAutoCommit())
          throw new Problem("invalid_argument", "commit requires manual transaction mode");
        connection.commit();
        tx = "manual_idle";
        yield object();
      }
      case "rollback" -> {
        noCursor();
        if (connection.getAutoCommit())
          throw new Problem("invalid_argument", "rollback requires manual transaction mode");
        connection.rollback();
        tx = "manual_idle";
        yield object();
      }
      case "close" -> {
        if (string(body, "policy").equals("reject_if_pending")
            && !tx.equals("auto_commit")
            && !tx.equals("manual_idle")) throw new Problem("busy", "transaction is pending");
        SQLException cleanupError = cleanupConnection();
        if (cleanupError != null) {
          operation.cleanupUncertain = true;
          broken = true;
          throw cleanupError;
        }
        closed = true;
        yield object();
      }
      default -> throw new Problem("unsupported", "unknown worker operation");
    };
  }

  static JsonObject connect(JsonObject body) throws Exception {
    if (connection != null)
      throw new Problem("invalid_argument", "worker already has a connection");
    String url = string(body, "url");
    Properties properties = new Properties();
    body.getAsJsonObject("properties")
        .entrySet()
        .forEach(
            e -> {
              String value = e.getValue().getAsString();
              properties.setProperty(e.getKey(), value);
              registerSecret(value);
            });
    registerSecret(url);
    long timeout = number(body, "connect_timeout_ms", 1, Integer.MAX_VALUE);
    int seconds = (int) Math.max(1, (timeout + 999) / 1000);
    if (url.startsWith("jdbc:postgresql:")) {
      properties.setProperty("connectTimeout", Integer.toString(seconds));
      properties.setProperty("loginTimeout", Integer.toString(seconds));
    }
    // Explicit parameters stay separate from command line/environment.
    JsonArray jars = body.getAsJsonArray("driver_jars");
    URL[] urls = new URL[jars.size()];
    for (int i = 0; i < urls.length; i++)
      urls[i] = Path.of(jars.get(i).getAsString()).toUri().toURL();
    driverLoader = new URLClassLoader(urls, JdbcWorker.class.getClassLoader());
    Class<?> driverClass = Class.forName(string(body, "driver_class"), true, driverLoader);
    Driver driver = (Driver) driverClass.getDeclaredConstructor().newInstance();
    if (!driver.acceptsURL(url))
      throw new Problem("invalid_argument", "driver does not accept URL");
    connection = driver.connect(url, properties);
    if (connection == null) throw new Problem("database", "driver declined connection");
    Boolean autoCommit = null;
    try {
      autoCommit = connection.getAutoCommit();
      if (!autoCommit) {
        connection.setAutoCommit(true);
        autoCommit = connection.getAutoCommit();
        if (!autoCommit) throw new SQLException("driver did not confirm auto-commit");
      }
      tx = "auto_commit";
    } catch (SQLFeatureNotSupportedException unsupported) {
      tx = "unknown";
    }
    DatabaseMetaData md = null;
    try {
      md = connection.getMetaData();
    } catch (SQLFeatureNotSupportedException unsupported) {
    }
    if (md != null) {
      try {
        product = md.getDatabaseProductName();
      } catch (SQLFeatureNotSupportedException unsupported) {
        product = "";
      }
    }
    JsonObject caps = object();
    for (String key :
        List.of(
            "transactions",
            "cancellation",
            "query_timeout",
            "metadata_catalogs",
            "metadata_schemas",
            "metadata_tables",
            "metadata_columns",
            "metadata_primary_keys",
            "streaming",
            "tls_verified")) caps.addProperty(key, "unknown");
    boolean postgres =
        product.equals("PostgreSQL") && driverClass.getName().equals("org.postgresql.Driver");
    cassandraTextAdapter = product.equals("Cassandra")
        && driverClass.getName().equals("com.ing.data.cassandra.jdbc.CassandraDriver");
    boolean sqlite = product.equals("SQLite") && driverClass.getName().equals("org.sqlite.JDBC");
    boolean knownAdapter =
        postgres
            || sqlite
            || (product.equals("Oracle")
                && driverClass.getName().equals("oracle.jdbc.OracleDriver"))
            || (product.equals("Neo4j")
                && driverClass.getName().equals("org.neo4j.jdbc.Neo4jDriver"))
            || (product.equals("Cassandra")
                && driverClass.getName().equals("com.ing.data.cassandra.jdbc.CassandraDriver"));
    if (md != null && knownAdapter) {
      try {
        caps.addProperty("transactions", md.supportsTransactions() ? "supported" : "unsupported");
      } catch (SQLFeatureNotSupportedException unsupported) {
      }
    }
    // These paths are implemented for PostgreSQL; compatibility tests define versions.
    if (postgres) {
      for (String key :
          List.of(
              "cancellation",
              "query_timeout",
              "metadata_catalogs",
              "metadata_schemas",
              "metadata_tables",
              "metadata_columns",
              "metadata_primary_keys")) caps.addProperty(key, "supported");
    }
    if (sqlite) {
      for (String key :
          List.of(
              "cancellation",
              "query_timeout",
              "metadata_tables",
              "metadata_columns",
              "metadata_primary_keys")) caps.addProperty(key, "supported");
    }
    String driverVersion = "", databaseVersion = "";
    if (md != null) {
      try {
        driverVersion = md.getDriverVersion();
      } catch (SQLFeatureNotSupportedException unsupported) {
      }
      try {
        databaseVersion = md.getDatabaseProductVersion();
      } catch (SQLFeatureNotSupportedException unsupported) {
      }
    }
    return object(
        "streaming_eligible",
        postgres,
        "auto_commit",
        autoCommit,
        "capabilities",
        caps,
        "driver_version",
        driverVersion,
        "database_version",
        databaseVersion);
  }

  static void closeCallCursor(Cursor c) throws SQLException {
    callCursors.remove(c.id);
    c.rows.close();
  }
  static void closeCall() throws SQLException {
    SQLException failure = null;
    for (Cursor c : new ArrayList<>(callCursors.values())) {
      try { closeCallCursor(c); } catch (SQLException e) { if (failure == null) failure = e; }
    }
    CallableStatement old = callable;
    callable = null; callId = null;
    if (old != null) try { old.close(); } catch (SQLException e) { if (failure == null) failure = e; }
    if (failure != null) { broken = true; tx = "unknown"; throw failure; }
  }
  static String quoteIdentifier(String name) throws Problem {
    if (name.isEmpty() || name.getBytes(StandardCharsets.UTF_8).length > 128
        || name.chars().anyMatch(c -> Character.isISOControl(c)))
      throw new Problem("invalid_argument", "invalid callable identifier");
    return "\"" + name.replace("\"", "\"\"") + "\"";
  }
  // Resolve only directly visible routines. Synonyms and overloaded routines are not
  // implicitly guessed; no user procedure is executed during this bounded check.
  static void verifyRoutine(List<String> names, Operation operation) throws Exception {
    String owner;
    try (PreparedStatement s = connection.prepareStatement("SELECT SYS_CONTEXT('USERENV','CURRENT_SCHEMA') FROM DUAL")) {
      operation.statement = s;
      try (ResultSet r = s.executeQuery()) { if (!r.next()) throw new Problem("unsupported", "current schema unavailable"); owner = r.getString(1); }
    }
    String predicate;
    List<String> args = new ArrayList<>();
    if (names.size() == 1) {
      predicate = "OWNER=? AND OBJECT_NAME=? AND PROCEDURE_NAME IS NULL";
      args.add(owner); args.add(names.get(0));
    } else if (names.size() == 2) {
      predicate = "(OWNER=? AND OBJECT_NAME=? AND PROCEDURE_NAME IS NULL) OR (OWNER=? AND OBJECT_NAME=? AND PROCEDURE_NAME=?)";
      args.add(names.get(0)); args.add(names.get(1)); args.add(owner); args.add(names.get(0)); args.add(names.get(1));
    } else {
      predicate = "OWNER=? AND OBJECT_NAME=? AND PROCEDURE_NAME=?";
      args.addAll(names);
    }
    try (PreparedStatement s = connection.prepareStatement("SELECT SUBPROGRAM_ID FROM ALL_PROCEDURES WHERE " + predicate)) {
      operation.statement = s; s.setMaxRows(2);
      for (int i = 0; i < args.size(); i++) s.setString(i + 1, args.get(i));
      try (ResultSet r = s.executeQuery()) {
        if (!r.next() || r.next()) throw new Problem("unsupported", "routine is absent, inaccessible or overloaded; select a unique direct routine");
      }
    } finally { operation.statement = null; }
  }
  static JsonObject call(JsonObject body, Operation operation) throws Exception {
    noCursor();
    if (!product.equals("Oracle")) throw new Problem("unsupported", "callable OUT support is Oracle-only");
    JsonObject request = body.getAsJsonObject("request");
    List<String> names = new ArrayList<>(), quoted = new ArrayList<>();
    for (JsonElement n : request.getAsJsonArray("name")) { names.add(n.getAsString()); quoted.add(quoteIdentifier(n.getAsString())); }
    if (names.isEmpty() || names.size() > 3) throw new Problem("invalid_argument", "expected 1..3 routine identifiers");
    JsonArray parameters = request.getAsJsonArray("parameters");
    boolean hasReturn = request.get("has_return").getAsBoolean();
    if (parameters.size() > 64 || (hasReturn && parameters.isEmpty())) throw new Problem("invalid_argument", "invalid call parameter count");
    int cursorCount = 0;
    for (int i = 0; i < parameters.size(); i++) {
      JsonObject p = parameters.get(i).getAsJsonObject();
      if (integer(p,"index",1,64) != i+1) throw new Problem("invalid_argument", "call indices must be contiguous");
      String mode = string(p,"direction");
      if (!Set.of("in","out","in_out").contains(mode) || (hasReturn && i == 0 && !mode.equals("out"))) throw new Problem("invalid_argument", "invalid call direction");
      if (p.get("sql_type").getAsInt() == Types.REF_CURSOR) {
        if (!mode.equals("out") || ++cursorCount > 16) throw new Problem("unsupported", "only up to 16 OUT cursors are supported");
      }
    }
    ScheduledFuture<?> timer = deadline(operation, number(body,"query_timeout_ms",0,Integer.MAX_VALUE));
    try {
      verifyRoutine(names, operation);
      if (operation.cancelled || operation.timedOut) throw new Problem(operation.timedOut ? "timeout" : "cancelled", "call interrupted before execution");
      String sql = "{" + (hasReturn ? "? = " : "") + "call " + String.join(".",quoted) + "(" + String.join(",", Collections.nCopies(parameters.size()-(hasReturn?1:0),"?")) + ")}";
      boolean fallback = false;
      // Retry only the OUT registration preparation, never execute or retrieval.
      while (true) {
        callable = connection.prepareCall(sql);
        operation.statement = callable;
        try {
          for (JsonElement e : parameters) {
            JsonObject p = e.getAsJsonObject(); int index=p.get("index").getAsInt(), type=p.get("sql_type").getAsInt();
            String mode=string(p,"direction");
            if (!mode.equals("in")) callable.registerOutParameter(index, fallback && type==Types.REF_CURSOR ? -10 : type);
            if (!mode.equals("out")) bind(callable,p);
          }
          break;
        } catch (SQLFeatureNotSupportedException unsupported) {
          callable.close(); callable = null;
          if (fallback || cursorCount==0) throw unsupported;
          fallback = true;
        }
      }
      callable.setFetchSize(integer(body,"fetch_size",1,10000));
      callable.setQueryTimeout(0);
      if (operation.cancelled || operation.timedOut) throw new Problem(operation.timedOut ? "timeout" : "cancelled", "call interrupted before execution");
      if (!connection.getAutoCommit()) { tx="unknown"; operation.implicitCommitPossible=true; }
      if (callable.execute() || updateCount(callable)!=-1)
        throw new Problem("multiple_results_unsupported", "implicit call results are outside the explicit OUT contract; side effects may have occurred", false);
      callId=Long.toString(nextResult++);
      JsonArray outputs=new JsonArray();
      for (JsonElement e:parameters) {
        JsonObject p=e.getAsJsonObject(); if (string(p,"direction").equals("in")) continue;
        int index=p.get("index").getAsInt(), type=p.get("sql_type").getAsInt();
        JsonObject output=object("index",index);
        if (type==Types.REF_CURSOR) {
          Object value=callable.getObject(index);
          if (value==null) output.addProperty("kind","null_cursor");
          else if (value instanceof ResultSet rows) {
            Cursor c=new Cursor(rows,callable,body); c.checkMore=false; c.fromCall=true;
            callCursors.put(c.id,c); output.addProperty("kind","cursor"); output.addProperty("result_id",c.id); output.add("columns",c.columns);
          } else throw new Problem("unsupported","OUT cursor is not a ResultSet");
        } else { output.addProperty("kind","scalar"); output.add("value",outValue(callable,index,type,integer(body,"max_cell_bytes",1,maxFrame))); }
        outputs.add(output);
        if (GSON.toJson(outputs).getBytes(StandardCharsets.UTF_8).length > integer(body,"max_page_bytes",1,maxFrame-4096))
          throw new Problem("value_too_large","OUT metadata and scalar values exceed response budget");
      }
      return object("call_id",callId,"outputs",outputs);
    } finally { if (timer!=null) timer.cancel(false); }
  }
  static JsonObject outValue(CallableStatement s,int index,int type,int max) throws Exception {
    Object value=s.getObject(index);
    if (value==null) return object("type","null");
    String tag; Object scalar;
    switch(type) {
      case Types.NUMERIC,Types.DECIMAL -> {tag="decimal";scalar=s.getBigDecimal(index).toPlainString();}
      case Types.BIGINT -> {tag="i64";scalar=Long.toString(s.getLong(index));}
      case Types.INTEGER,Types.SMALLINT,Types.TINYINT -> {tag="i32";scalar=s.getInt(index);}
      case Types.BOOLEAN,Types.BIT -> {tag="bool";scalar=s.getBoolean(index);}
      case Types.VARCHAR,Types.NVARCHAR,Types.CHAR,Types.NCHAR -> {tag="text";scalar=s.getString(index);}
      case Types.VARBINARY,Types.BINARY -> {tag="bytes";byte[] bytes=s.getBytes(index);if(bytes.length>max)throw new Problem("value_too_large","OUT value exceeds cell budget");scalar=Base64.getEncoder().encodeToString(bytes);}
      default -> throw new Problem("unsupported","unsupported scalar OUT JDBC type");
    }
    if (scalar instanceof String text && text.getBytes(StandardCharsets.UTF_8).length>max)
      throw new Problem("value_too_large","OUT value exceeds cell budget");
    return object("type",tag,"value",scalar);
  }

  static JsonObject worksheetCapabilities() throws Exception {
    noCursor();
    String savepoints = "unknown";
    try {
      savepoints = connection.getMetaData().supportsSavepoints() ? "supported" : "unsupported";
    } catch (SQLFeatureNotSupportedException ignored) { }
    return object("savepoints", savepoints, "callable_ref_cursors", product.equals("Oracle") ? "supported" : "unsupported");
  }

  static void releaseApplySavepoint(Savepoint savepoint) throws SQLException {
    // ojdbc17 on actual 19c/26ai rejects releaseSavepoint (ORA-17023). Oracle's
    // named savepoint is reused per session: resetting the same name moves the mark,
    // bounding retained savepoints to one until explicit commit/rollback clears it.
    if (!product.equals("Oracle")) connection.releaseSavepoint(savepoint);
  }

  static JsonObject apply(JsonObject body, Operation operation) throws Exception {
    noCursor();
    if (!(tx.equals("manual_idle") || tx.equals("manual_active")) || connection.getAutoCommit())
      throw new Problem("invalid_argument", "Apply requires a healthy manual transaction");
    if (!connection.getMetaData().supportsSavepoints())
      throw new Problem("unsupported", "Apply requires JDBC savepoints");
    JsonArray updates = body.getAsJsonArray("updates");
    if (updates.isEmpty() || updates.size() > 1000)
      throw new Problem("invalid_argument", "Apply requires 1..1000 updates");
    String previous = tx;
    Savepoint savepoint = product.equals("Oracle")
        ? connection.setSavepoint(APPLY_SAVEPOINT) : connection.setSavepoint();
    ScheduledFuture<?> timer = deadline(operation, number(body, "query_timeout_ms", 0, Integer.MAX_VALUE));
    boolean rolledBack = false;
    boolean rollbackAttempted = false;
    try {
      for (int i = 0; i < updates.size(); i++) {
        JsonObject update = updates.get(i).getAsJsonObject();
        try (PreparedStatement statement = connection.prepareStatement(string(update, "sql"))) {
          operation.statement = statement;
          if (operation.cancelled || operation.timedOut) throw new Problem(operation.timedOut ? "timeout" : "cancelled", "Apply interrupted");
          for (JsonElement parameter : update.getAsJsonArray("parameters")) bind(statement, parameter.getAsJsonObject());
          tx = "manual_active";
          if (statement.execute()) throw new Problem("unsupported", "Apply returned a result set");
          long count = updateCount(statement);
          if (statement.getMoreResults() || updateCount(statement) != -1)
            throw new Problem("multiple_results_unsupported", "Apply returned additional results", false);
          if (count != 1) {
            rollbackAttempted = true;
            connection.rollback(savepoint);
            rolledBack = true;
            tx = previous;
            releaseApplySavepoint(savepoint);
            return object("kind", "conflict", "index", i, "affected", count < 0 ? null : count);
          }
        } finally { operation.statement = null; }
      }
      if (operation.cancelled || operation.timedOut) throw new Problem(operation.timedOut ? "timeout" : "cancelled", "Apply interrupted");
      releaseApplySavepoint(savepoint);
      return object("kind", "applied", "rows", updates.size());
    } catch (Exception error) {
      try {
        if (rollbackAttempted && !rolledBack) throw new SQLException("savepoint rollback failed");
        if (!rollbackAttempted) connection.rollback(savepoint);
        if (connection.getAutoCommit()) throw new SQLException("manual transaction mode lost");
        tx = previous;
        operation.recovered = true;
      } catch (Exception rollbackError) {
        tx = "unknown";
        operation.cleanupUncertain = true;
        error.addSuppressed(rollbackError);
      }
      // Savepoint release failure does not undo a confirmed rollback. Preserve original error.
      if (operation.recovered && !rolledBack) {
        try { releaseApplySavepoint(savepoint); } catch (Exception ignored) { }
      }
      throw error;
    } finally {
      if (timer != null) timer.cancel(false);
    }
  }

  static JsonObject execute(JsonObject body, Operation operation) throws Exception {
    noCursor();
    if (product.equals("Oracle")
        && (tx.startsWith("manual_") || tx.equals("unknown"))
        && body.has("implicit_commit_possible")
        && body.get("implicit_commit_possible").getAsBoolean()) {
      tx = "unknown";
      operation.implicitCommitPossible = true;
    }
    // JDBC defaults to a forward-only, read-only cursor. Drivers choose holdability;
    // the session closes the cursor explicitly before any transaction boundary.
    PreparedStatement statement = connection.prepareStatement(string(body, "sql"));
    operation.statement = statement;
    boolean retained = false;
    ScheduledFuture<?> timer = null;
    try {
      if (operation.cancelled)
        throw new Problem("cancelled", "operation cancelled before execution");
      statement.setFetchSize(integer(body, "fetch_size", 1, 10000));
      long rowLimit = number(body, "row_limit", 1, Integer.MAX_VALUE - 1);
      statement.setMaxRows((int) rowLimit + 1);
      long timeout = number(body, "query_timeout_ms", 0, Integer.MAX_VALUE);
      // pgJDBC and Oracle native timers are ambiguous with user cancel. Our independent
      // timer records the first cause before cancel, preserving an unambiguous category.
      statement.setQueryTimeout(
          (product.equals("PostgreSQL") || product.equals("Oracle"))
              ? 0 : (int) ((timeout + 999) / 1000));
      timer = deadline(operation, timeout);
      JsonArray parameters = body.getAsJsonArray("parameters");
      for (JsonElement parameter : parameters) bind(statement, parameter.getAsJsonObject());
      if (tx.startsWith("manual_")) tx = "manual_active";
      if (statement.execute()) {
        cursor = new Cursor(statement.getResultSet(), statement, body);
        retained = true;
        JsonObject result =
            object("kind", "rows", "result_id", cursor.id, "columns", cursor.columns);
        result.add("page", page(cursor, cursor.pageRows));
        return result;
      }
      long count = updateCount(statement);
      if (statement.getMoreResults() || updateCount(statement) != -1)
        throw new Problem(
            "multiple_results_unsupported",
            "multiple JDBC results are unsupported; side effects may have occurred",
            false);
      return object("kind", "update", "affected", count < 0 ? null : count);
    } finally {
      if (timer != null) timer.cancel(false);
      if (!retained) statement.close();
    }
  }

  // JDBC's no-argument getMoreResults closes the current result and is more widely implemented.
  // JDBC 4.2 large update counts are optional for older/graph drivers; the int API is exact
  // over its reported range, and -1 remains "no update count".
  static long updateCount(Statement statement) throws SQLException {
    try {
      return statement.getLargeUpdateCount();
    } catch (SQLFeatureNotSupportedException | UnsupportedOperationException unsupported) {
      return statement.getUpdateCount();
    }
  }

  static void bind(PreparedStatement statement, JsonObject parameter) throws Exception {
    int index = integer(parameter, "index", 1, Integer.MAX_VALUE),
        type = parameter.get("sql_type").getAsInt(),
        scale = parameter.get("scale_or_length").getAsInt();
    JsonObject v = parameter.getAsJsonObject("value");
    String tag = string(v, "type");
    if (tag.equals("null")) {
      String name = optional(parameter, "type_name");
      if (name == null) statement.setNull(index, type);
      else statement.setNull(index, type, name);
      return;
    }
    JsonElement p = v.get("value");
    Object value =
        switch (tag) {
          case "bool" -> p.getAsBoolean();
          case "i32" -> p.getAsInt();
          case "i64" -> Long.parseLong(p.getAsString());
          case "f64" -> parseDouble(p.getAsString());
          case "decimal" -> new BigDecimal(p.getAsString());
          case "text" -> p.getAsString();
          case "bytes" -> Base64.getDecoder().decode(p.getAsString());
          case "date" -> LocalDate.parse(p.getAsString());
          case "time" -> LocalTime.parse(p.getAsString());
          case "timestamp" -> LocalDateTime.parse(p.getAsString());
          case "timestamp_tz" -> OffsetDateTime.parse(p.getAsString());
          default -> throw new Problem("unsupported", "unsupported parameter type");
        };
    // Oracle rejects byte[] + Types.BLOB in setObject (ORA-17004). Use the
    // standard BLOB-specific binding without changing RAW/VARBINARY semantics.
    if (product.equals("Oracle") && type == Types.BLOB && value instanceof byte[] bytes) {
      if (scale != 0 && scale != bytes.length)
        throw new Problem("invalid_argument", "BLOB length differs from supplied bytes");
      statement.setBlob(index, new ByteArrayInputStream(bytes), bytes.length);
      return;
    }
    try {
      statement.setObject(index, value, type, scale);
    } catch (SQLFeatureNotSupportedException unsupported) {
      // Preserve requested decimal scale and stream-length semantics. For an ordinary
      // scalar with no scale/length, JDBC's three-argument overload carries the same type.
      if (scale != 0 || tag.equals("decimal")) throw unsupported;
      statement.setObject(index, value, type);
    }
  }

  static double parseDouble(String v) {
    return switch (v) {
      case "inf", "Infinity" -> Double.POSITIVE_INFINITY;
      case "-inf", "-Infinity" -> Double.NEGATIVE_INFINITY;
      default -> Double.parseDouble(v);
    };
  }

  static JsonObject metadata(JsonObject body, Operation operation) throws Exception {
    noCursor();
    if (tx.startsWith("manual_")) tx = "manual_active";
    JsonObject request = body.getAsJsonObject("request");
    DatabaseMetaData md = connection.getMetaData();
    String catalog = optional(request, "catalog"), schema = optional(request, "schema_pattern");
    ResultSet rows =
        switch (string(request, "kind")) {
          case "catalogs" -> md.getCatalogs();
          case "schemas" -> md.getSchemas(catalog, optional(request, "pattern"));
          case "tables" -> {
            JsonArray ts = request.getAsJsonArray("types");
            String[] types = new String[ts.size()];
            for (int i = 0; i < types.length; i++) types[i] = ts.get(i).getAsString();
            yield md.getTables(
                catalog,
                schema,
                optional(request, "table_pattern"),
                types.length == 0 ? null : types);
          }
          case "columns" ->
              md.getColumns(
                  catalog,
                  schema,
                  optional(request, "table_pattern"),
                  optional(request, "column_pattern"));
          case "primary_keys" ->
              md.getPrimaryKeys(catalog, string(request, "schema"), string(request, "table"));
          default -> throw new Problem("unsupported", "unsupported metadata request");
        };
    try {
      Statement statement = rows.getStatement();
      operation.statement = statement;
      cursor = new Cursor(rows, statement, body);
      cursor.checkMore = false;
      JsonObject result = object("kind", "rows", "result_id", cursor.id, "columns", cursor.columns);
      result.add("page", page(cursor, cursor.pageRows));
      return result;
    } catch (Exception e) {
      rows.close();
      throw e;
    }
  }

  static JsonObject page(Cursor c, int count) throws Exception {
    JsonArray result = new JsonArray();
    int bytes = 2;
    boolean more = false, limited = false;
    while (result.size() < count && c.count < c.rowLimit) {
      JsonArray row = c.lookahead;
      c.lookahead = null;
      if (row == null) {
        if (!c.rows.next()) {
          c.end = true;
          break;
        }
        row = row(c);
      }
      int size = GSON.toJson(row).getBytes(StandardCharsets.UTF_8).length;
      if (size + 2 > c.maxPage)
        throw new Problem("value_too_large", "row exceeds page byte budget");
      if (bytes + size + (result.isEmpty() ? 0 : 1) > c.maxPage) {
        c.lookahead = row;
        break;
      }
      bytes += size + (result.isEmpty() ? 0 : 1);
      result.add(row);
      c.count++;
    }
    if (c.count >= c.rowLimit) {
      more = c.lookahead != null || (!c.end && c.rows.next());
      limited = more;
    } else {
      if (!c.end && c.lookahead == null) {
        if (c.rows.next()) c.lookahead = row(c);
        else c.end = true;
      }
      more = c.lookahead != null;
    }
    JsonObject response =
        object(
            "rows",
            result,
            "has_more",
            more && !limited,
            "limit_reached",
            limited,
            "rows_read",
            c.count);
    if (!more || limited) {
      // Additional JDBC results must not disappear behind a successful first result.
      if (c.statement != null && !limited && c.checkMore) {
        c.rows.close();
        if (c.statement.getMoreResults() || updateCount(c.statement) != -1)
          throw new Problem(
              "multiple_results_unsupported",
              "multiple JDBC results are unsupported; side effects may have occurred",
              false);
      }
      if (c.fromCall) closeCallCursor(c); else closeCursor();
    }
    return response;
  }

  static JsonArray row(Cursor c) throws Exception {
    JsonArray row = new JsonArray();
    ResultSetMetaData md = c.rows.getMetaData();
    for (int i = 1; i <= md.getColumnCount(); i++)
      row.add(value(c.rows, i, md.getColumnType(i), md.getColumnTypeName(i), c.maxCell));
    return row;
  }

  static JsonObject value(ResultSet rows, int i, int type, String typeName, int max)
      throws Exception {
    String tag;
    Object value;
    switch (type) {
      case Types.BOOLEAN, Types.BIT -> {
        tag = "bool";
        value = rows.getBoolean(i);
      }
      case Types.TINYINT, Types.SMALLINT, Types.INTEGER -> {
        Object number = rows.getObject(i);
        if (number instanceof Long) {
          tag = "i64";
          value = number.toString();
        } else {
          tag = "i32";
          value = rows.getInt(i);
        }
      }
      case Types.BIGINT -> {
        tag = "i64";
        value = Long.toString(rows.getLong(i));
      }
      case Types.FLOAT, Types.REAL, Types.DOUBLE -> {
        tag = "f64";
        value = Double.toString(rows.getDouble(i));
      }
      case Types.NUMERIC, Types.DECIMAL -> {
        tag = "decimal";
        BigDecimal decimal = rows.getBigDecimal(i);
        value = decimal == null ? null : decimal.toPlainString();
      }
      case Types.DATE -> {
        tag = "date";
        Object date = rows.getObject(i, LocalDate.class);
        value = date == null ? null : date.toString();
      }
      case Types.TIME -> {
        tag = "time";
        Object time = rows.getObject(i, LocalTime.class);
        value = time == null ? null : time.toString();
      }
      case Types.TIMESTAMP -> {
        if (typeName.equals("timestamptz")) {
          tag = "timestamp_tz";
          Object timestamp = rows.getObject(i, OffsetDateTime.class);
          value = timestamp == null ? null : timestamp.toString();
        } else {
          tag = "timestamp";
          Object timestamp = rows.getObject(i, LocalDateTime.class);
          value = timestamp == null ? null : timestamp.toString();
        }
      }
      case Types.TIMESTAMP_WITH_TIMEZONE -> {
        tag = "timestamp_tz";
        Object timestamp = rows.getObject(i, OffsetDateTime.class);
        value = timestamp == null ? null : timestamp.toString();
      }
      case Types.BINARY, Types.VARBINARY, Types.LONGVARBINARY, Types.BLOB -> {
        tag = "bytes";
        InputStream stream = rows.getBinaryStream(i);
        value =
            stream == null ? null : Base64.getEncoder().encodeToString(limitedBytes(stream, max));
      }
      case Types.CHAR,
          Types.VARCHAR,
          Types.LONGVARCHAR,
          Types.NCHAR,
          Types.NVARCHAR,
          Types.LONGNVARCHAR,
          Types.CLOB,
          Types.NCLOB -> {
        tag = "text";
        // ING 5.0.5 getCharacterStream delegates to getBytes, which requests a
        // ByteBuffer codec even for TEXT. Its getString uses the proper text codec.
        // Driver-side scalar materialization remains bounded by the worker heap;
        // the common UTF-8 check below enforces our returned-cell budget.
        value = cassandraTextAdapter ? rows.getString(i) : limitedText(rows.getCharacterStream(i), max);
      }
      case Types.OTHER -> {
        if (!Set.of("uuid", "json", "jsonb").contains(typeName))
          throw new Problem("unsupported", "unsupported vendor SQL type: " + typeName);
        tag = "text";
        value = limitedText(rows.getCharacterStream(i), max);
      }
      case Types.NULL -> {
        return object("type", "null");
      }
      default -> throw new Problem("unsupported", "unsupported JDBC SQL type: " + type);
    }
    if (value == null || rows.wasNull()) return object("type", "null");
    if (value instanceof String text
        && !tag.equals("bytes")
        && text.getBytes(StandardCharsets.UTF_8).length > max)
      throw new Problem("value_too_large", "cell exceeds byte budget");
    return object("type", tag, "value", value);
  }

  static byte[] limitedBytes(InputStream stream, int max) throws Exception {
    try (stream) {
      byte[] bytes = stream.readNBytes(max + 1);
      if (bytes.length > max)
        throw new Problem("value_too_large", "binary cell exceeds byte budget");
      return bytes;
    }
  }

  static String limitedText(Reader reader, int max) throws Exception {
    if (reader == null) return null;
    try (reader) {
      StringBuilder text = new StringBuilder();
      char[] buffer = new char[Math.min(max + 1, 4096)];
      int n;
      while ((n = reader.read(buffer)) != -1) {
        text.append(buffer, 0, n);
        if (text.length() > max)
          throw new Problem("value_too_large", "text cell exceeds byte budget");
      }
      String value = text.toString();
      if (value.getBytes(StandardCharsets.UTF_8).length > max)
        throw new Problem("value_too_large", "text cell exceeds byte budget");
      return value;
    }
  }

  static JsonArray columns(ResultSetMetaData md) throws SQLException {
    JsonArray columns = new JsonArray();
    for (int i = 1; i <= md.getColumnCount(); i++) {
      int nullable = md.isNullable(i);
      columns.add(
          object(
              "ordinal",
              i,
              "name",
              md.getColumnName(i),
              "label",
              md.getColumnLabel(i),
              "jdbc_type",
              md.getColumnType(i),
              "type_name",
              md.getColumnTypeName(i),
              "nullable",
              nullable == ResultSetMetaData.columnNullableUnknown
                  ? null
                  : nullable == ResultSetMetaData.columnNullable,
              "precision",
              Math.max(0, md.getPrecision(i)),
              "scale",
              md.getScale(i)));
    }
    return columns;
  }

  static void finish(Operation operation) {
    synchronized (operation) {
      ACTIVE.compareAndSet(operation, null);
      BUSY.set(false);
    }
  }

  static ScheduledFuture<?> deadline(Operation operation, long timeout) {
    if (!product.equals("SQLite") && !product.equals("PostgreSQL") && !product.equals("Oracle")) return null;
    long started = System.nanoTime();
    // SQLite resets a pre-execution interrupt when its VM starts. Reassert cancellation
    // only for this active generation until JDBC returns; never target the next query.
    return TIMERS.scheduleWithFixedDelay(
        () -> {
          synchronized (operation) {
            if (ACTIVE.get() != operation) return;
            if (!operation.cancelled
                && timeout > 0
                && TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - started) >= timeout)
              operation.timedOut = true;
            if (!operation.cancelled && !operation.timedOut) return;
            try {
              if (operation.statement != null) operation.statement.cancel();
            } catch (SQLException ignored) {
            }
          }
        },
        0,
        25,
        TimeUnit.MILLISECONDS);
  }

  static void cancel(String id, JsonObject body) {
    try {
      String target = string(body, "target_id");
      Operation operation = ACTIVE.get();
      if (operation == null) {
        success(id, object("operation_id", target, "status", "already_finished"));
        return;
      }
      synchronized (operation) {
        if (ACTIVE.get() != operation || !operation.id.equals(target)) {
          success(id, object("operation_id", target, "status", "already_finished"));
          return;
        }
        operation.cancelled = true;
        Statement statement = operation.statement;
        if (statement != null) statement.cancel();
      }
      success(id, object("operation_id", target, "status", "requested"));
    } catch (SQLFeatureNotSupportedException e) {
      success(id, object("operation_id", optional(body, "target_id"), "status", "unsupported"));
    } catch (Throwable error) {
      failure(id, error);
    }
  }

  static void noCursor() throws Problem {
    if (cursor != null || callable != null) throw new Problem("busy", "close the active result or call first");
  }

  static void requireCursor(String id) throws Problem {
    if (cursor == null || !cursor.id.equals(id))
      throw new Problem("invalid_argument", "stale or foreign result handle");
  }

  static void closeCursor() throws SQLException {
    Cursor c = cursor;
    cursor = null;
    if (c != null) {
      try {
        c.rows.close();
      } finally {
        if (c.statement != null) c.statement.close();
      }
    }
  }

  static SQLException cleanupConnection() {
    SQLException failure = null;
    try {
      closeCursor();
      closeCall();
    } catch (Exception error) {
      failure = cleanupFailure(error);
    }
    Connection c = connection;
    connection = null;
    if (c != null) {
      try {
        if (!c.getAutoCommit()) c.rollback();
      } catch (Exception error) {
        if (failure == null) failure = cleanupFailure(error);
      }
      try {
        c.close();
      } catch (Exception error) {
        if (failure == null) failure = cleanupFailure(error);
      }
    }
    if (driverLoader != null)
      try {
        driverLoader.close();
      } catch (Exception error) {
        if (failure == null) failure = cleanupFailure(error);
      }
    tx = "unknown";
    return failure;
  }

  static SQLException cleanupFailure(Exception error) {
    return error instanceof SQLException sql ? sql : new SQLException("JDBC cleanup failed", error);
  }

  static void cleanupAfterFailure(String op, Throwable error) {
    if (op.startsWith("call")) {
      try { closeCall(); } catch (Exception ignored) { tx = "unknown"; broken = true; }
    }
    if (op.equals("execute") || op.equals("fetch") || op.equals("metadata")) {
      try {
        closeCursor();
      } catch (Exception ignored) {
      }
    }
    if (connection != null) {
      try {
        if (!connection.getAutoCommit()) {
          if (error instanceof SQLException && !tx.equals("unknown")) tx = "manual_failed";
        }
      } catch (Exception ignored) {
        tx = "unknown";
      }
    }
  }

  static JsonObject state() {
    return object(
        "connection",
        closed ? "closed" : broken ? "broken" : BUSY.get() ? "busy" : "ready",
        "transaction",
        tx);
  }

  static void registerSecret(String value) {
    if (value.isEmpty()) return;
    SECRETS.add(value);
    String encoded = URLEncoder.encode(value, StandardCharsets.UTF_8);
    SECRETS.add(encoded);
    SECRETS.add(encoded.replace("+", "%20"));
  }

  static void success(String id, JsonObject body) {
    try {
      send(object("version", 1, "id", id, "ok", true, "body", body, "session_state", state()));
    } catch (Exception e) {
      Runtime.getRuntime().halt(3);
    }
  }

  static boolean oracleCancellation(SQLException error) {
    // Preserve the outer SQLState/code, but recognize a documented recursive SQL
    // envelope only when it contains the specific cancelled-operation error.
    SQLException current = error;
    for (int i=0; current!=null && i<16; i++, current=current.getNextException()) {
      if (current.getErrorCode()==1013) return true;
      if (current.getErrorCode()==604 && current.getMessage()!=null
          && current.getMessage().contains("ORA-01013:")) return true;
    }
    return false;
  }

  static void failure(String id, Throwable error) {
    failure(id, error, null);
  }

  static void failure(String id, Throwable error, Operation operation) {
    try {
      String kind = "database", sqlState = null;
      Integer vendor = null;
      boolean known = true;
      String message = error.getMessage();
      if (error instanceof SQLException sql) {
        sqlState = sql.getSQLState();
        vendor = sql.getErrorCode();
      }
      if (error instanceof Problem p) {
        kind = p.kind;
        known = p.known;
      } else if (error instanceof SQLFeatureNotSupportedException) {
        kind = "unsupported";
      } else if (error instanceof SQLTimeoutException) {
        kind = "timeout";
      } else if (error instanceof SQLException sql) {
        sqlState = sql.getSQLState();
        vendor = sql.getErrorCode();
        if ("57014".equals(sqlState)) kind = "cancelled";
        if (sqlState != null && sqlState.startsWith("08")) {
          known = false;
          tx = "unknown";
          broken = true;
        }
      } else if (error instanceof IllegalArgumentException || error instanceof JsonParseException) {
        kind = "invalid_argument";
      } else if (error instanceof IOException) {
        kind = "worker_exited";
        known = false;
      } else {
        kind = "unsupported";
      }
      if (error instanceof SQLException && sqlState != null && sqlState.startsWith("08")) {
        known = false;
        tx = "unknown";
        broken = true;
      }
      if (error instanceof SQLException && operation != null) {
        if (operation.timedOut) kind = "timeout";
        else if (operation.cancelled && product.equals("SQLite") && vendor != null && vendor == 9)
          kind = "cancelled";
        else if (operation.cancelled && product.equals("Oracle") && oracleCancellation((SQLException) error))
          kind = "cancelled";
      }
      if (operation != null && (operation.implicitCommitPossible || operation.cleanupUncertain))
        known = false;
      if (message == null) message = "JDBC operation failed";
      List<String> orderedSecrets = new ArrayList<>(SECRETS);
      orderedSecrets.sort(Comparator.comparingInt(String::length).reversed());
      for (String secret : orderedSecrets) message = message.replace(secret, "[REDACTED]");
      if (message.length() > 4096) message = message.substring(0, 4096);
      JsonObject err =
          object(
              "kind",
              kind,
              "message",
              message,
              "operation_id",
              id,
              "sql_state",
              sqlState,
              "vendor_code",
              vendor,
              "session_state",
              state(),
              "outcome_known",
              known);
      send(object("version", 1, "id", id, "ok", false, "error", err, "session_state", state()));
    } catch (Exception e) {
      Runtime.getRuntime().halt(4);
    }
  }

  static synchronized void send(JsonObject value) throws IOException {
    byte[] bytes = GSON.toJson(value).getBytes(StandardCharsets.UTF_8);
    if (bytes.length > maxFrame) throw new IOException("response exceeds frame limit");
    OUT.writeInt(bytes.length);
    OUT.write(bytes);
    OUT.flush();
  }

  static JsonObject readFrame() throws Exception {
    int length;
    try {
      length = IN.readInt();
    } catch (EOFException eof) {
      return null;
    }
    if (length <= 0 || length > maxFrame) throw new IOException("invalid frame size");
    byte[] bytes = new byte[length];
    IN.readFully(bytes);
    String text =
        StandardCharsets.UTF_8
            .newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
            .decode(ByteBuffer.wrap(bytes))
            .toString();
    JsonReader reader = new JsonReader(new StringReader(text));
    reader.setStrictness(Strictness.STRICT);
    JsonElement value = readJson(reader, 0);
    if (reader.peek() != JsonToken.END_DOCUMENT || !value.isJsonObject())
      throw new IOException("invalid frame document");
    return value.getAsJsonObject();
  }

  static JsonElement readJson(JsonReader reader, int depth) throws Exception {
    if (depth > 32) throw new IOException("JSON depth limit");
    return switch (reader.peek()) {
      case BEGIN_OBJECT -> {
        JsonObject object = new JsonObject();
        Set<String> keys = new HashSet<>();
        reader.beginObject();
        while (reader.hasNext()) {
          String name = reader.nextName();
          if (!keys.add(name)) throw new IOException("duplicate JSON key");
          object.add(name, readJson(reader, depth + 1));
        }
        reader.endObject();
        yield object;
      }
      case BEGIN_ARRAY -> {
        JsonArray array = new JsonArray();
        reader.beginArray();
        while (reader.hasNext()) array.add(readJson(reader, depth + 1));
        reader.endArray();
        yield array;
      }
      case STRING -> new JsonPrimitive(reader.nextString());
      case NUMBER -> new JsonPrimitive(new BigDecimal(reader.nextString()));
      case BOOLEAN -> new JsonPrimitive(reader.nextBoolean());
      case NULL -> {
        reader.nextNull();
        yield JsonNull.INSTANCE;
      }
      default -> throw new IOException("unexpected JSON token");
    };
  }

  static JsonObject object(Object... args) {
    JsonObject o = new JsonObject();
    for (int i = 0; i < args.length; i += 2) o.add((String) args[i], GSON.toJsonTree(args[i + 1]));
    return o;
  }

  static String string(JsonObject o, String key) throws Problem {
    if (o == null
        || !o.has(key)
        || !o.get(key).isJsonPrimitive()
        || !o.get(key).getAsJsonPrimitive().isString())
      throw new Problem("invalid_argument", "missing string field: " + key);
    return o.get(key).getAsString();
  }

  static String optional(JsonObject o, String key) {
    return o.has(key) && !o.get(key).isJsonNull() ? o.get(key).getAsString() : null;
  }

  static long number(JsonObject o, String key, long min, long max) throws Problem {
    try {
      long n = o.get(key).getAsBigDecimal().longValueExact();
      if (n < min || n > max) throw new ArithmeticException();
      return n;
    } catch (Exception e) {
      throw new Problem("invalid_argument", "invalid numeric option: " + key);
    }
  }

  static int integer(JsonObject o, String key, int min, int max) throws Problem {
    return (int) number(o, key, min, max);
  }
}
