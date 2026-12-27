"""Builds the bundled fonts from the Geist release.

The app carries its own tiny text renderer, which has no OpenType layout
engine. So the two things it needs from one are baked in here instead:
tabular digits become the default digits, and kerning is written out as a
flat, sorted pair table.
"""
import struct, sys, io
from fontTools import subset
from fontTools.ttLib import TTFont

SRC = sys.argv[1]
OUT = "assets/fonts"
KEEP = list(range(0x20, 0x7F)) + list(range(0xA0, 0x180)) + [
    0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2026, 0x2122, 0x2212, 0xD7, 0xB0]
KERN = list(range(0x21, 0x7F))


def digits_to_tabular(f):
    if "GSUB" not in f:
        return
    gsub = f["GSUB"].table
    swap = {}
    for rec in gsub.FeatureList.FeatureRecord:
        if rec.FeatureTag == "tnum":
            for li in rec.Feature.LookupListIndex:
                for st in gsub.LookupList.Lookup[li].SubTable:
                    st = getattr(st, "ExtSubTable", st)
                    swap.update(getattr(st, "mapping", {}))
    for t in f["cmap"].tables:
        for cp in range(0x30, 0x3A):
            if cp in t.cmap and t.cmap[cp] in swap:
                t.cmap[cp] = swap[t.cmap[cp]]


def kerning(f):
    """(left character, right character) -> adjustment, straight from GPOS."""
    cmap = f.getBestCmap()
    glyphs = {cmap[c] for c in KERN if c in cmap}
    pairs = {}
    gpos = f["GPOS"].table
    lookups = []
    for rec in gpos.FeatureList.FeatureRecord:
        if rec.FeatureTag == "kern":
            lookups += rec.Feature.LookupListIndex
    for li in sorted(set(lookups)):
        done = set()
        for st in gpos.LookupList.Lookup[li].SubTable:
            st = getattr(st, "ExtSubTable", st)
            if st.LookupType != 2:
                continue
            cov = set(st.Coverage.glyphs)
            if st.Format == 1:
                for i, left in enumerate(st.Coverage.glyphs):
                    if left not in glyphs:
                        continue
                    for r in st.PairSet[i].PairValueRecord:
                        k = (left, r.SecondGlyph)
                        if r.SecondGlyph in glyphs and k not in done:
                            done.add(k)
                            v = getattr(r.Value1, "XAdvance", 0) or 0
                            pairs[k] = pairs.get(k, 0) + v
            else:
                c1, c2 = st.ClassDef1.classDefs, st.ClassDef2.classDefs
                for left in glyphs & cov:
                    row = st.Class1Record[c1.get(left, 0)].Class2Record
                    for right in glyphs:
                        k = (left, right)
                        if k in done:
                            continue
                        done.add(k)
                        v = getattr(row[c2.get(right, 0)].Value1, "XAdvance", 0) or 0
                        if v:
                            pairs[k] = pairs.get(k, 0) + v
    char = {g: c for c, g in cmap.items() if c in KERN}
    # Under one percent of the letter size nobody can see it at these sizes.
    return sorted((char[a], char[b], max(-127, min(127, v))) for (a, b), v in pairs.items() if abs(v) >= 9)


for name, sans in [("geist-sans/Geist-Regular", 1), ("geist-sans/Geist-Medium", 1), ("geist-sans/Geist-SemiBold", 1),
                   ("geist-mono/GeistMono-Regular", 0), ("geist-mono/GeistMono-Medium", 0)]:
    f = TTFont(f"{SRC}/{name}.ttf")
    if sans:
        digits_to_tabular(f)
    keep = KEEP if sans else list(range(0x20, 0x7F)) + [0xD7, 0xB0, 0x2013, 0x2014, 0x2026]
    o = subset.Options()
    o.layout_features = ["kern"] if sans else []
    o.hinting = False
    o.glyph_names = False
    o.notdef_outline = True
    o.name_IDs = [0, 1, 2, 13]
    o.drop_tables += ["GSUB", "GDEF", "DSIG", "meta", "STAT", "OS/2", "post", "gasp"]
    s = subset.Subsetter(o)
    s.populate(unicodes=keep)
    s.subset(f)
    base = name.split("/")[1]
    if sans:
        # Round trip so glyph ids are final.
        b = io.BytesIO(); f.save(b); b.seek(0); f = TTFont(b)
        if base == "Geist-Medium":
            # The weights kern almost alike, so one table serves all three.
            pairs = kerning(f)
            with open(f"{OUT}/kern.bin", "wb") as k:
                for a, c, v in pairs:
                    k.write(struct.pack("<BBb", a, c, v))
            print(len(pairs), "kerning pairs")
    if "GPOS" in f:
        del f["GPOS"]
    f.save(f"{OUT}/{base}.ttf")
