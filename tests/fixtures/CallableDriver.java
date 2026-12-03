import java.lang.reflect.*;
import java.sql.*;
import java.math.BigDecimal;
import java.util.*;
import java.util.logging.Logger;

/** Test-only Oracle-shaped JDBC surface for producer ownership and pre-execute fallback. */
public final class CallableDriver implements Driver {
  int calls;
  boolean auto=true;
  boolean fallback;
  boolean failCursorClose;
  boolean wrappedCancel;
  Object proxy(Class<?> type,InvocationHandler handler){return Proxy.newProxyInstance(getClass().getClassLoader(),new Class<?>[]{type},handler);}
  public Connection connect(String url,Properties props){
    fallback=url.endsWith("fallback");
    failCursorClose=url.endsWith("closefail");
    wrappedCancel=url.endsWith("cancelwrapped");
    DatabaseMetaData meta=(DatabaseMetaData)proxy(DatabaseMetaData.class,(p,m,a)->switch(m.getName()){
      case "getDatabaseProductName" -> "Oracle";
      case "supportsSavepoints","supportsTransactions" -> true;
      default -> throw new SQLFeatureNotSupportedException();
    });
    return (Connection)proxy(Connection.class,(p,m,a)->switch(m.getName()){
      case "getAutoCommit" -> auto;
      case "setAutoCommit" -> {auto=(Boolean)a[0];yield null;}
      case "getMetaData" -> meta;
      case "prepareStatement" -> metadata((String)a[0]);
      case "prepareCall" -> callable();
      case "close","rollback","commit" -> null;
      default -> throw new SQLFeatureNotSupportedException();
    });
  }
  PreparedStatement metadata(String sql){
    return (PreparedStatement)proxy(PreparedStatement.class,(p,m,a)->switch(m.getName()){
      case "setString","setMaxRows","cancel","close" -> null;
      case "executeQuery" -> rows(new Object[][]{{sql.contains("SYS_CONTEXT")?"FIXTURE":1}},new boolean[]{false});
      default -> throw new SQLFeatureNotSupportedException();
    });
  }
  CallableStatement callable(){
    boolean[] closed={false};
    java.util.concurrent.atomic.AtomicBoolean cancelled=new java.util.concurrent.atomic.AtomicBoolean();
    return (CallableStatement)proxy(CallableStatement.class,(p,m,a)->switch(m.getName()){
      case "registerOutParameter" -> {
        if(fallback && (Integer)a[1]==Types.REF_CURSOR)throw new SQLFeatureNotSupportedException("standard cursor registration unavailable","0A000",77);
        yield null;
      }
      case "setFetchSize","setQueryTimeout","setObject" -> null;
      case "cancel" -> {cancelled.set(true);yield null;}
      case "execute" -> {calls++;if(wrappedCancel){for(int i=0;i<400&&!cancelled.get();i++)Thread.sleep(5);throw new SQLException("ORA-00604: recursive SQL error\nORA-01013: user requested cancel","60000",604);}yield false;}
      case "getLargeUpdateCount" -> -1L;
      case "getObject" -> (Integer)a[0]==3?new BigDecimal(calls):rows(new Object[][]{{1},{2},{3}},closed);
      case "getBigDecimal" -> new BigDecimal(calls);
      case "close" -> {closed[0]=true;yield null;}
      default -> throw new SQLFeatureNotSupportedException();
    });
  }
  ResultSet rows(Object[][] data,boolean[] producerClosed){
    int[] pos={-1};boolean[] closed={false};
    ResultSetMetaData md=(ResultSetMetaData)proxy(ResultSetMetaData.class,(p,m,a)->switch(m.getName()){
      case "getColumnCount" -> 1;
      case "getColumnName","getColumnLabel" -> "ID";
      case "getColumnType" -> Types.INTEGER;
      case "getColumnTypeName" -> "INTEGER";
      case "isNullable" -> ResultSetMetaData.columnNoNulls;
      case "getPrecision" -> 10;
      case "getScale" -> 0;
      default -> throw new SQLFeatureNotSupportedException();
    });
    return (ResultSet)proxy(ResultSet.class,(p,m,a)->{
      if(!m.getName().equals("close")&&(producerClosed[0]||closed[0]))throw new SQLException("producer/result closed too early");
      return switch(m.getName()){
        case "next" -> ++pos[0]<data.length;
        case "getString" -> String.valueOf(data[pos[0]][0]);
        case "getInt" -> ((Number)data[pos[0]][0]).intValue();
        case "getObject" -> data[pos[0]][0];
        case "getMetaData" -> md;
        case "wasNull" -> false;
        case "close" -> {closed[0]=true;if(calls>0 && failCursorClose){failCursorClose=false;throw new SQLException("cursor close failed","HY000",80);}yield null;}
        default -> throw new SQLFeatureNotSupportedException();
      };
    });
  }
  public boolean acceptsURL(String url){return url.startsWith("jdbc:oracle:");}
  public DriverPropertyInfo[] getPropertyInfo(String u,Properties p){return new DriverPropertyInfo[0];}
  public int getMajorVersion(){return 1;}public int getMinorVersion(){return 0;}
  public boolean jdbcCompliant(){return false;}public Logger getParentLogger(){return Logger.getGlobal();}
}
