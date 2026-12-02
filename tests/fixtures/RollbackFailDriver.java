import java.lang.reflect.Proxy;
import java.nio.file.*;
import java.sql.*;
import java.util.Properties;
import java.util.logging.Logger;

/** Test-only driver verifying explicit rollback failures are not hidden on close. */
public final class RollbackFailDriver implements Driver {
  public Connection connect(String url, Properties props) {
    boolean[] auto = {true};
    return (Connection)
        Proxy.newProxyInstance(
            getClass().getClassLoader(),
            new Class<?>[] {Connection.class},
            (p, m, a) ->
                switch (m.getName()) {
                  case "getAutoCommit" -> auto[0];
                  case "setAutoCommit" -> {
                    auto[0] = (Boolean) a[0];
                    yield null;
                  }
                  case "getMetaData" -> throw new SQLFeatureNotSupportedException();
                  case "rollback" -> throw new SQLException("fixture rollback failed", "40001", 71);
                  case "close" -> {
                    Files.writeString(Path.of(props.getProperty("marker")), "close-attempted");
                    yield null;
                  }
                  default -> throw new SQLFeatureNotSupportedException();
                });
  }

  public boolean acceptsURL(String url) {
    return url.startsWith("jdbc:rollback-fail:");
  }

  public DriverPropertyInfo[] getPropertyInfo(String u, Properties p) {
    return new DriverPropertyInfo[0];
  }

  public int getMajorVersion() {
    return 1;
  }

  public int getMinorVersion() {
    return 0;
  }

  public boolean jdbcCompliant() {
    return false;
  }

  public Logger getParentLogger() {
    return Logger.getGlobal();
  }
}
