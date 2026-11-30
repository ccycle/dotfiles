if any(.[]; ($want - .labels) == [])
then "pass\tA runner's server-side labels cover runs-on \($want | join(","))"
else "fail\tNo runner's server-side labels cover runs-on \($want | join(",")) (runners: \(map("\(.name)=\(.labels | join(","))") | join("; ")))"
end
