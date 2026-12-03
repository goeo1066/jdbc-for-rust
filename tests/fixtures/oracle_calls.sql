create or replace package jdbc_matrix.JDBC_TEST_CALLS as
  procedure OPEN_RESULTS(n in number, a out sys_refcursor, b out sys_refcursor,
    nul out sys_refcursor, empty_rows out sys_refcursor, label out varchar2, total out number);
  function OPEN_RETURN(n in number) return sys_refcursor;
  function EXECUTIONS return number;
  procedure OVERLOADED(n number);
  procedure OVERLOADED(n varchar2);
end;
/
create or replace package body jdbc_matrix.JDBC_TEST_CALLS as
  calls number := 0;
  procedure OPEN_RESULTS(n in number, a out sys_refcursor, b out sys_refcursor,
    nul out sys_refcursor, empty_rows out sys_refcursor, label out varchar2, total out number) is
  begin
    calls := calls + 1;
    open a for select level as ID from dual connect by level <= n;
    open b for select cast(unistr('\D55C\AE00') || ';cursor' as varchar2(100)) as TXT, cast(null as varchar2(10)) as NIL from dual;
    nul := null;
    open empty_rows for select cast(1 as number) as ID from dual where 1=0;
    label := unistr('\D55C\AE00'); total := 9007199254740993;
  end;
  function OPEN_RETURN(n in number) return sys_refcursor is r sys_refcursor;
  begin
    calls := calls + 1;
    open r for select level as ID from dual connect by level <= n;
    return r;
  end;
  function EXECUTIONS return number is begin return calls; end;
  procedure OVERLOADED(n number) is begin calls := calls + 1000; end;
  procedure OVERLOADED(n varchar2) is begin calls := calls + 1000; end;
end;
/
