"""One-time repeatability check. Run after building the unmodified snapshot."""
from run import ROOT, BASE, BIN, sp, json, hashlib
args = [BIN,'--engine','test-server-7x8-speed8','--teams',350,'--size',823,'--turns',900,
        '--map-seed',29000,'--world-seed',29000,'--rival-seed',39000,'--player-table','--lineup',BASE,'--copies',12]
if __name__=='__main__':
    d=json.loads(sp.check_output(list(map(str,args)),creationflags=sp.BELOW_NORMAL_PRIORITY_CLASS))
    print(hashlib.sha256(BIN.read_bytes()).hexdigest())
    (ROOT/'check-base.json').write_text(json.dumps(d['seats']))
