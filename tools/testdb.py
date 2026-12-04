import sys
from mmdb_writer import MMDBWriter
from netaddr import IPSet
w = MMDBWriter(ip_version=6, ipv4_compatible=True, database_type='DBIP-Country-Lite', languages=['de','en'], description={'de':'Test','en':'Test'})
def c(code, de, en): return {'country': {'iso_code': code, 'names': {'de': de, 'en': en}}}
w.insert_network(IPSet(['80.0.0.0/8','91.0.0.0/8','176.0.0.0/8','185.0.0.0/16']), c('DE','Deutschland','Germany'))
w.insert_network(IPSet(['45.0.0.0/8','185.220.0.0/16']), c('RU','Russland','Russia'))
w.insert_network(IPSet(['52.0.0.0/8','8.8.8.0/24']), c('US','Vereinigte Staaten','United States'))
w.insert_network(IPSet(['84.0.0.0/8']), c('NL','Niederlande','Netherlands'))
w.to_db_file(sys.argv[1])
