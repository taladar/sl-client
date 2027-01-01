// probe: comms/map-rate
// drive: touch
//
// How often a script may point the same avatar at a place: a second call in
// one touch is dropped on Second Life, and this tells a limit on time from
// one on the event. The first touch calls llMapDestination again after ever
// longer waits, the call's own sleep included; a second touch then calls at
// once. Each call's x is its number, so the notes say which arrived, and
// what a call slept is timed, as a dropped one may not sleep.
string ID = "comms/map-rate";

integer calls;
integer touches;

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

point(float waited)
{
    ++calls;
    emit("point", " call=" + (string)calls + " waited=" + (string)waited);
    llResetTime();
    llMapDestination(llGetRegionName(), <(float)calls, 20.0, 30.0>, ZERO_VECTOR);
    emit("slept", " call=" + (string)calls + " seconds=" + (string)llGetTime());
}

// Call again once `seconds` have passed since the last call.
again(float seconds)
{
    llSleep(seconds - llGetTime());
    point(llGetTime());
}

default
{
    state_entry()
    {
        emit("start", " region=" + q(llGetRegionName())
            + " channel=" + q(llGetEnv("sim_channel"))
            + " version=" + q(llGetEnv("sim_version")));
        llSetTimerEvent(20.0);
        emit("waiting", " drive=touch");
    }

    touch_start(integer count)
    {
        ++touches;
        if (touches == 1)
        {
            llSetTimerEvent(0.0);
            point(0.0);
            again(2.0);
            again(4.0);
            again(6.0);
            again(8.0);
            again(10.0);
            again(15.0);
            again(20.0);
            again(25.0);
            llSetTimerEvent(20.0);
            emit("waiting", " drive=touch");
        }
        else if (touches == 2)
        {
            point(llGetTime());
            llSetTimerEvent(0.0);
            emit("end", "");
        }
    }

    timer()
    {
        llSetTimerEvent(0.0);
        emit("timed-out", " touches=" + (string)touches);
        emit("end", "");
    }
}
