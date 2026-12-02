import java.lang.reflect.Proxy;
import java.sql.*;
import java.util.Properties;
import java.util.logging.Logger;

/** Test-only driver: a valid connection with explicitly unsupported optional APIs. */
public final class LimitedDriver implements Driver {
  public Connection connect(String url, Properties properties) {
    return (Connection)
        Proxy.newProxyInstance(
            getClass().getClassLoader(),
            new Class<?>[] {Connection.class},
            (proxy, method, args) -> {
              return switch (method.getName()) {
                case "close" -> null;
                case "isClosed" -> false;
                case "toString" -> "LimitedDriver test connection";
                default ->
                    throw new SQLFeatureNotSupportedException("fixture optional API", "0A000", 24);
              };
            });
  }

  public boolean acceptsURL(String url) {
    return url.startsWith("jdbc:limited:");
  }

  public DriverPropertyInfo[] getPropertyInfo(String url, Properties properties) {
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
