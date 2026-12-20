import duckdb
duckdb.sql("""
COPY (
  SELECT id1, id2, count(*) AS n, sum(v1) AS s, avg(v2) AS m
  FROM read_csv_auto('bench/big.csv')
  WHERE v2 > 10
  GROUP BY id1, id2
  ORDER BY s DESC, id1, id2
) TO 'bench/out.csv' (HEADER)
""")
