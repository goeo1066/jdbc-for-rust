import java.lang.reflect.*;
import java.sql.*;
import java.util.*;
import java.util.logging.Logger;

/** Test-only count/rollback faults. No production switches or actual database. */
public final class WorksheetDriver implements Driver {
  public Connection connect(String url, Properties properties) {
    String mode=url.substring(url.lastIndexOf(':')+1);
    boolean[] auto={true};
    Savepoint point=new Savepoint(){ public int getSavepointId(){return 1;} public String getSavepointName(){return "fixture";} };
    DatabaseMetaData meta=(DatabaseMetaData)Proxy.newProxyInstance(getClass().getClassLoader(),new Class<?>[]{DatabaseMetaData.class},(p,m,a)->switch(m.getName()){
      case "getDatabaseProductName" -> "Fixture";
      case "supportsSavepoints" -> !mode.equals("unsupported");
      case "supportsTransactions" -> {if(mode.equals("manualsupported"))yield true;if(mode.equals("autosupported"))yield false;throw new SQLFeatureNotSupportedException();}
      default -> throw new SQLFeatureNotSupportedException();
    });
    return (Connection)Proxy.newProxyInstance(getClass().getClassLoader(),new Class<?>[]{Connection.class},(p,m,a)->switch(m.getName()){
      case "getAutoCommit" -> auto[0];
      case "setAutoCommit" -> { if(!mode.equals("ignoremode"))auto[0]=(Boolean)a[0];yield null; }
      case "getMetaData" -> meta;
      case "setSavepoint" -> point;
      case "releaseSavepoint" -> {if(mode.equals("releasefail"))throw new SQLException("release failed","HY000",32);yield null;}
      case "rollback" -> {if(mode.equals("rollbackfail"))throw new SQLException("rollback failed","HY000",31);yield null;}
      case "commit","close" -> null;
      case "prepareStatement" -> statement(mode);
      default -> throw new SQLFeatureNotSupportedException();
    });
  }
  PreparedStatement statement(String mode) {
    boolean[] more={false};
    return (PreparedStatement)Proxy.newProxyInstance(getClass().getClassLoader(),new Class<?>[]{PreparedStatement.class},(p,m,a)->switch(m.getName()){
      case "execute" -> false;
      case "getLargeUpdateCount" -> more[0] ? -1L : mode.equals("many") ? 2L : mode.equals("releasefail") ? 1L : -1L;
      case "getMoreResults" -> {more[0]=true;yield false;}
      case "setObject","setNull","close","cancel" -> null;
      default -> throw new SQLFeatureNotSupportedException();
    });
  }
  public boolean acceptsURL(String url){return url.startsWith("jdbc:worksheet:");}
  public DriverPropertyInfo[] getPropertyInfo(String u,Properties p){return new DriverPropertyInfo[0];}
  public int getMajorVersion(){return 1;} public int getMinorVersion(){return 0;}
  public boolean jdbcCompliant(){return false;} public Logger getParentLogger(){return Logger.getGlobal();}
}
