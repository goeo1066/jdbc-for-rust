import java.sql.*;
import java.util.Properties;
import java.util.logging.Logger;

/** Test-only JDBC driver exercising SQLException subclasses, never product code. */
public final class FailingDriver implements Driver {
  public Connection connect(String url, Properties properties) throws SQLException {
    if (url.endsWith(":secrets"))
      throw new SQLException(
          "user="
              + properties.getProperty("user")
              + " password="
              + properties.getProperty("password")
              + " encoded="
              + java.net.URLEncoder.encode(
                  properties.getProperty("password"), java.nio.charset.StandardCharsets.UTF_8),
          "28000",
          55);
    if (url.endsWith(":timeout")) throw new SQLTimeoutException("fixture timeout", "HYT00", 1234);
    if (url.endsWith(":unsupported"))
      throw new SQLFeatureNotSupportedException("fixture unsupported", "0A000", 5678);
    throw new SQLException("fixture failure", "42000", 9012);
  }

  public boolean acceptsURL(String url) {
    return url.startsWith("jdbc:fixture:");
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
