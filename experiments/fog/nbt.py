"""A tiny NBT reader/writer (stdlib only) that keeps tag types, for patching small world files.

A value is kept as (tag_id, payload); compounds are dicts of name -> (tag_id, payload) in file
order, lists are (element_tag_id, [payload, ...]).
"""
import gzip
import struct

END, BYTE, SHORT, INT, LONG, FLOAT, DOUBLE, BYTE_ARRAY, STRING, LIST, COMPOUND, INT_ARRAY, LONG_ARRAY = range(13)


class _Reader:
    def __init__(self, data):
        self.data, self.pos = data, 0

    def take(self, n):
        v = self.data[self.pos:self.pos + n]
        self.pos += n
        return v

    def unpack(self, fmt):
        size = struct.calcsize(fmt)
        return struct.unpack(fmt, self.take(size))[0]

    def string(self):
        return self.take(self.unpack('>H')).decode('utf-8')

    def payload(self, t):
        if t == BYTE: return self.unpack('>b')
        if t == SHORT: return self.unpack('>h')
        if t == INT: return self.unpack('>i')
        if t == LONG: return self.unpack('>q')
        if t == FLOAT: return self.unpack('>f')
        if t == DOUBLE: return self.unpack('>d')
        if t == BYTE_ARRAY: return self.take(self.unpack('>i'))
        if t == STRING: return self.string()
        if t == LIST:
            et = self.unpack('>b')
            return (et, [self.payload(et) for _ in range(self.unpack('>i'))])
        if t == COMPOUND:
            out = {}
            while True:
                tt = self.unpack('>b')
                if tt == END:
                    return out
                name = self.string()
                out[name] = (tt, self.payload(tt))
        if t == INT_ARRAY:
            n = self.unpack('>i')
            return list(struct.unpack(f'>{n}i', self.take(4 * n)))
        if t == LONG_ARRAY:
            n = self.unpack('>i')
            return list(struct.unpack(f'>{n}q', self.take(8 * n)))
        raise ValueError(f'bad tag {t}')


def _write(out, t, v):
    if t == BYTE: out += struct.pack('>b', v)
    elif t == SHORT: out += struct.pack('>h', v)
    elif t == INT: out += struct.pack('>i', v)
    elif t == LONG: out += struct.pack('>q', v)
    elif t == FLOAT: out += struct.pack('>f', v)
    elif t == DOUBLE: out += struct.pack('>d', v)
    elif t == BYTE_ARRAY: out += struct.pack('>i', len(v)) + v
    elif t == STRING:
        b = v.encode('utf-8')
        out += struct.pack('>H', len(b)) + b
    elif t == LIST:
        et, items = v
        out += struct.pack('>bi', et, len(items))
        for item in items:
            _write(out, et, item)
    elif t == COMPOUND:
        for name, (tt, vv) in v.items():
            out += struct.pack('>b', tt)
            _write(out, STRING, name)
            _write(out, tt, vv)
        out += b'\0'
    elif t == INT_ARRAY: out += struct.pack(f'>i{len(v)}i', len(v), *v)
    elif t == LONG_ARRAY: out += struct.pack(f'>i{len(v)}q', len(v), *v)
    else: raise ValueError(f'bad tag {t}')


def load_gz(path):
    """Returns the root compound (a dict) of a gzipped NBT file."""
    r = _Reader(gzip.decompress(open(path, 'rb').read()))
    assert r.unpack('>b') == COMPOUND
    r.string()
    return r.payload(COMPOUND)


def save_gz(path, root):
    out = bytearray(b'\x0a')
    _write(out, STRING, '')
    _write(out, COMPOUND, root)
    with open(path, 'wb') as f:
        f.write(gzip.compress(bytes(out), mtime=0))
