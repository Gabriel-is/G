import duckdb
duckdb.sql("""
COPY (
  SELECT d.grp, count(*) AS n, sum(f.v * d.w) AS total
  FROM read_csv_auto('bench/facts.csv') f
  LEFT JOIN read_csv_auto('bench/dims.csv') d USING (key)
  WHERE d.grp IS NOT NULL
  GROUP BY d.grp
  ORDER BY d.grp
) TO 'bench/out.csv' (HEADER)
""")
