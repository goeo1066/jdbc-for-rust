import java.lang.reflect.Proxy;
import java.sql.*;
import java.util.Properties;
import java.util.logging.Logger;

/** Unknown driver claiming transactions, with metadata that deliberately blocks. */
public final class SlowMetadataDriver implements Driver {
  public Connection connect(String url, Properties props) {
    DatabaseMetaData metadata =
        (DatabaseMetaData)
            Proxy.newProxyInstance(
                getClass().getClassLoader(),
                new Class<?>[] {DatabaseMetaData.class},
                (p, m, a) ->
                    switch (m.getName()) {
                      case "getDatabaseProductName" -> "UnverifiedFixture";
                      case "getDriverVersion", "getDatabaseProductVersion" -> "1";
                      case "supportsTransactions" -> true;
                      case "getCatalogs" -> {
                        Thread.sleep(10000);
                        throw new SQLException("late fixture metadata", "HY000", 61);
                      }
                      case "getSchemas" ->
                          throw new SQLException("fixture metadata failed", "42000", 62);
                      default -> throw new SQLFeatureNotSupportedException();
                    });
    return (Connection)
        Proxy.newProxyInstance(
            getClass().getClassLoader(),
            new Class<?>[] {Connection.class},
            (p, m, a) ->
                switch (m.getName()) {
                  case "getAutoCommit" -> true;
                  case "close" -> null;
                  case "getMetaData" -> metadata;
                  default -> throw new SQLFeatureNotSupportedException();
                });
  }

  public boolean acceptsURL(String url) {
    return url.startsWith("jdbc:slow-metadata:");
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
