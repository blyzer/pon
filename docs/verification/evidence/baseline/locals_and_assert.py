"""locals() before and after branches and nested functions, and `assert` with a rebound name."""


def branches(flag):
    if flag:
        y = 1
    else:
        z = 2
    return sorted(locals())


def nested():
    z = 5

    def k():
        pass

    return sorted(locals())


for call in (lambda: branches(True), nested):
    try:
        print(call())
    except Exception as error:
        print(type(error).__name__, error)
AssertionError = KeyError
try:
    assert 0
except BaseException as error:
    print(type(error).__name__)
