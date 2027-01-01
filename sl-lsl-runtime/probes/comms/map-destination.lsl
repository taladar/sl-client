// probe: comms/map-destination
// drive: touch
//
// What llMapDestination sends the avatar it points at a place, which the
// runner notes as it arrives: the region's name, the position, the look-at
// and the flags that tell a viewer whether to open its map. First outside a
// touch, where an object that is not worn should point nobody anywhere.
// Then one place in each of the owner's touches, as Second Life sends only
// the first of a touch (comms/map-rate): this region with a look-at, a
// region by a name in another case, one that does not exist, no name at all,
// a position with fractions, one outside a region and one below the ground.
// Last in the other avatar's touch.
string ID = "comms/map-destination";

integer step;

string q(string s)
{
    s = llDumpList2String(llParseStringKeepNulls(s, ["\\"], []), "\\\\");
    s = llDumpList2String(llParseStringKeepNulls(s, ["\""], []), "\\\"");
    s = llDumpList2String(llParseStringKeepNulls(s, ["\n"], []), "\\n");
    return "\"" + s + "\"";
}

emit(string rec, string fields)
{
    llOwnerSay("PROBE " + ID + " rec=" + rec + fields);
}

point(string how, string region, vector at, vector look)
{
    emit("point", " how=" + how + " region=" + q(region)
        + " at=" + q((string)at) + " look=" + q((string)look));
    llMapDestination(region, at, look);
}

default
{
    state_entry()
    {
        emit("start", " region=" + q(llGetRegionName())
            + " channel=" + q(llGetEnv("sim_channel"))
            + " version=" + q(llGetEnv("sim_version")));
        point("untouched", llGetRegionName(), <128.0, 128.0, 30.0>, ZERO_VECTOR);
        llSetTimerEvent(20.0);
        emit("waiting", " drive=touch");
    }

    touch_start(integer count)
    {
        ++step;
        string here = llGetRegionName();
        if (step == 1)
        {
            point("here", here, <10.0, 20.0, 30.0>, <1.0, 0.0, 0.0>);
        }
        else if (step == 2)
        {
            point("other-case", llToUpper(here), <10.0, 20.0, 30.0>, ZERO_VECTOR);
        }
        else if (step == 3)
        {
            point("no-such", "No Such Region Here", <10.0, 20.0, 30.0>, ZERO_VECTOR);
        }
        else if (step == 4)
        {
            point("unnamed", "", <10.0, 20.0, 30.0>, ZERO_VECTOR);
        }
        else if (step == 5)
        {
            point("fractions", here, <10.25, 20.75, 30.5>, ZERO_VECTOR);
        }
        else if (step == 6)
        {
            point("outside", here, <300.0, -20.0, 5000.0>, ZERO_VECTOR);
        }
        else if (step == 7)
        {
            point("below", here, <10.0, 20.0, -30.0>, ZERO_VECTOR);
        }
        else if (step == 8)
        {
            point("other-avatar", here, <10.0, 20.0, 30.0>, ZERO_VECTOR);
            llSetTimerEvent(0.0);
            emit("end", "");
        }
        if (step < 7)
        {
            llSetTimerEvent(20.0);
            emit("waiting", " drive=touch");
        }
        else if (step == 7)
        {
            llSetTimerEvent(20.0);
            emit("waiting", " drive=touch by=other");
        }
    }

    timer()
    {
        llSetTimerEvent(0.0);
        emit("timed-out", " step=" + (string)step);
        emit("end", "");
    }
}
