"""Measure stateless Patch block evaluation with the installed Python package."""

from statistics import median
from time import process_time_ns
from tracemalloc import get_traced_memory, start, stop

from ufor.envelfo import LFO, Affine, Product, Sum

from envelfo.patch import PreparedPatch, observe_block


def main() -> None:
    body = PreparedPatch(
        envelfos={
            'a': LFO(rate=1),
            'b': LFO(rate=2),
            'sum': Sum(inputs=['a', 'b']),
            'scaled': Affine(input='sum', scale=0.25, offset=0.5),
            'product': Product(inputs=['scaled', 'a']),
        },
        outputs={'level': 'product'},
    )
    for frames in (128, 4096):
        signals = {'a': [0.25] * frames, 'b': [0.75] * frames}
        assert observe_block(body, signals)['level'] == [0.1875] * frames
        times: list[float] = []
        for _ in range(7):
            begin = process_time_ns()
            for _ in range(32768 // frames):
                observe_block(body, signals)
            times.append((process_time_ns() - begin) / 32768)
        start()
        observe_block(body, signals)
        _, peak = get_traced_memory()
        stop()
        print(f'{frames} frames, {median(times):.0f} CPU ns/frame, {peak} peak bytes')


if __name__ == '__main__':
    main()
